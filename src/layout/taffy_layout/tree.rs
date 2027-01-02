//! The box tree as seen by Taffy.
//!
//! The tree holds layout state for the ECS box hierarchy. Taffy node IDs carry the entity's
//! index and generation. Taffy's low-level traits are implemented on [`UmbruchTree`], which also gives
//! the measure functions access to the inline formatting contexts.

use crate::style::properties::calc::Calc;
use specs::{Entity, ReadStorage, WriteStorage};
use rustc_hash::FxHashMap as HashMap;
use std::num::NonZeroU32;
use std::ops::{Index, IndexMut};
use std::{cell::Cell, rc::Rc};
use umbruch_paginate::BoxRef;
use taffy::geometry::{Line, Point, Size};
use taffy::style::AvailableSpace;

/// How far short of the width of its longest line a box may be (in pixels) and still not break it:
/// the widths that Taffy adds up for the tracks of a grid differ from the measured ones by
/// rounding errors.
const MAX_CONTENT_SLACK: f32 = 0.01;
use taffy::tree::{
    AxisStaticEdge, AxisStaticPosition, Baselines, Cache, Layout, LayoutInput, LayoutOutput,
    NodeId, OofCandidate, OofPositioningArea, RequestedAxis, RunMode, SizingMode,
};
use taffy::{
    BlockContext, CacheTree, LayoutBlockContainer, LayoutContainingBlock, LayoutFlexboxContainer,
    LayoutGridContainer, LayoutPartialTree, MaybeMath, MaybeResolve, ResolveOrZero, TraversePartialTree, TraverseTree,
    compute_block_layout, compute_cached_layout, compute_flexbox_layout, compute_grid_layout,
    compute_hidden_layout, compute_leaf_layout,
};

use crate::layout::absolute::shrink_to_fit;
use crate::layout::components::{
    ImageBox, IntrinsicSize, TableCellSpan, TableColumns, TextRun,
};
use crate::layout::inline::{InlineFormattingContext, InlineView};
use crate::ecs_hierarchy::{Hierarchy, WriteHierarchy};
use crate::style::properties::computed::{ComputedValues, PixelLength};

use super::style::{is_out_of_flow, taffy_style_in};
use crate::layout::inline::LineShape;
use crate::layout::writing_mode::Flow;
use super::limits::Limits;
use super::replaced;
use super::table::{GridTracks, TableStructure};
use super::window::Windowed;
use taffy::DetailedGridInfo;

/// What is inside of a box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Content {
    /// Block-level boxes: the in-flow children of the node.
    Blocks,
    /// Inline content: the box has an [`InlineFormattingContext`], which is measured and broken
    /// into lines as a whole.
    Inline,
    /// A box without children whose size is its [`IntrinsicSize`], if it has one.
    Replaced,
    /// A table, laid out as a grid of its cells (see [`super::table`]). The children of the node
    /// are the grid items.
    Table,
}

#[derive(Debug)]
pub(super) struct Node {
    pub entity: Entity,
    /// The style in the logical axes of the flow of the node (see `flow`): the one that the
    /// box is laid out with, as a container and as an item of a container of the same flow.
    pub style: taffy::Style,
    /// The flow of the content of the box: `writing-mode`.
    pub flow: Flow,
    /// Whether the flow of the box is vertical when the one of its parent is horizontal, or the
    /// other way round: an orthogonal flow. It is laid out on its own, with the available space
    /// of its parent turned around, and its parent sees it with `item_style`.
    pub orthogonal: bool,
    /// The style of an orthogonal flow in the logical axes of its parent.
    pub item_style: Option<taffy::Style>,
    /// `justify-self` and `align-self` as resolved for the container (`resolve_self_alignment`),
    /// which `item_style` has to be given again when it is made.
    pub resolved_self: (Option<crate::style::properties::specified::SelfAlignment>, Option<crate::style::properties::specified::SelfAlignment>),
    pub content: Content,
    /// The keywords in the least and the largest sizes of the box, if there are any, which `style` cannot
    /// have (see [`super::limits`]).
    pub limits: Option<Box<Limits>>,
    /// Whether the box is a flex or grid container and there is such a keyword in the heights of its items.
    pub holds_limits: bool,
    /// Whether one of its children has `fit-content` as its least or largest width.
    pub holds_fits: bool,
    /// The height that percentages in the box are of while it is laid out, if it is not the one that it gets.
    pub percent_height: Option<f32>,
    /// Whether an anonymous cell’s row height is indefinite for percentage resolution.
    pub table_cell_height_is_indefinite: bool,
    /// Whether the box scrolls and has a height that is a percentage of the one of the cell that it
    /// is in, which the height of the table gives: it is of no height where the height of the row is
    /// found out.
    pub scrolls_in_cell: bool,
    /// The children of the node in document order, including the out-of-flow ones. A node with
    /// inline content only has out-of-flow children.
    child_cursor: Cell<Option<ChildCursor>>,
    /// The `inline-block` boxes in the inline content of this node. They are not children of
    /// the node but laid out on their own (see [`UmbruchTree::layout_atom`]).
    pub atoms: Vec<NodeId>,
    /// Whether the sizes of the `inline-block` boxes were given to the inline context.
    pub atoms_done: bool,
    /// The out-of-flow boxes this node is the containing block of.
    pub hoisted: Vec<NodeId>,
    /// The out-of-flow boxes in an `inline-block` box that no box in it is the containing block
    /// of (as the box was laid out last): the box that has it on a line passes them on.
    pub atom_oof: Vec<OofCandidate>,
    /// How the boxes of a table are arranged in its grid.
    pub table: Option<Box<TableStructure>>,
    /// The tracks of a grid container after layout.
    pub grid_tracks: Option<GridTracks>,
    /// What the grid layout found out about a grid container: the grid areas that the out-of-flow
    /// boxes of the grid are placed in.
    pub detailed: taffy::DetailedLayoutInfo<String>,
    /// Whether the in-flow children are laid out from right to left: the node is a block, flex or
    /// grid container or a table with `direction: rtl`. Taffy only lays out left to right, so the
    /// layout is mirrored afterwards (see [`UmbruchTree::mirror_children`]).
    pub mirror_rtl: bool,
    /// Whether the left and right insets and margins of this out-of-flow box were swapped, because
    /// its parent is mirrored: the box is mirrored with the layout of its containing block.
    pub mirrored_oof: bool,
    /// The boxes that this box was in, from the outermost one, if it was moved to the root to be
    /// on the first page (see `flow::pin_to_first_page`) and its horizontal position is static.
    pub pinned_from: Vec<NodeId>,
    /// How far the content of a table cell is moved down in the cell, for `vertical-align:
    /// middle` and `bottom` (the cell box itself fills its row).
    pub content_shift: f32,
    /// The borders of a cell, row, row group or table of a table with collapsing borders (see
    /// [`super::collapse`]).
    pub collapsed: Option<crate::layout::components::EdgeValues<crate::layout::components::CollapsedEdge>>,
    /// Where the box is in the flow of the document, if it is part of it (see [`super::flow`]).
    pub span: Option<super::window::Span>,
    /// The style of the box in the window that is shown to Taffy (see [`super::window`]).
    pub window_style: Option<taffy::Style>,
    /// The style that the container of the box sees in the window, if the box is laid out as a whole and cut
    /// ([`Windowed::Cut`]): with a height of its own, it would be as high as that to the container.
    pub window_item: Option<Box<taffy::Style>>,
    /// Whether the box is laid out differently in the window than as a whole.
    pub windowed: Windowed,
    /// Whether the margins at the top and at the bottom of the content of a box that is split as its own lane are dropped with the
    /// ones of the box.
    pub drops_margins: (bool, bool),
    /// What Taffy keeps of a box that is laid out differently in the window ([`Windowed::Changed`]), until the next window.
    pub window_cache: Option<Box<taffy::tree::Cache>>,
    /// The width the lines of the paragraph were last broken for, and its `text-indent`,
    /// as the measure function was given them when the box was laid out for real.
    pub measured: Option<(f32, f32)>,
    /// What the floats of its block formatting context take of the lines of this paragraph, as
    /// the last pass over the context found (see [`UmbruchTree::refine_float_shapes`]).
    pub float_shape: Vec<LineShape>,
    /// The `clear` of the paragraph itself, if it was cleared because its first line did not fit
    /// beside floats.
    pub float_clear: Option<taffy::Clear>,
    /// The `width` of the box itself, if the page gives it the one that the paginator found beside
    /// floats.
    pub float_width: Option<taffy::Dimension>,
    /// How far the box is below the text in front of it beside floats.
    pub float_gap: Option<f32>,
    /// Whether there are floats beside the text in the box.
    pub holds_floats: bool,
    /// Whether some of these floats are beside the text of the box itself, if it starts a formatting context.
    pub own_floats: bool,
    /// Which cache has the layout of the box that the boxes in it have now, if any: the one that lasts as long as the window
    /// (`true`) or the other one.
    pub laid_out_in: Option<bool>,
    /// Whether the box is a table, a grid or a flex container that has no floats in it, or is in one:
    /// the floats of a page change nothing in it, and of the container only the width and the margins.
    pub beyond_floats: bool,
    /// The shape that the lines of the paragraph were last broken for (see
    /// [`InlineFormattingContext::shape`]), as `measured` is the width.
    pub shape: Vec<LineShape>,
    /// The inline context of a box with `inline-block` boxes as it was before their widths were
    /// applied, and the line width and the height that the boxes were laid out for. Together
    /// they let a layout at another width size the boxes again (see [`super::subtree`]).
    pub atoms_before: Option<Box<(crate::layout::inline::ParagraphCopy, f32, Option<f32>)>>,
    /// What a container with columns knows about them, if the box is one (see [`super::columns`]).
    pub columns: Option<Box<super::columns::ColumnsNode>>,
    /// Whether the box is an item of a flex or grid container.
    pub is_item: bool,
    /// The table rows that are split together, if the box is the first of them: a container of a flow, whose cells have a
    /// `lane` (see [`super::rows`]).
    pub rows: Option<Rc<super::rows::RowsNode>>,
    /// What a flex or grid container that is split between its lines knows about them (see [`super::lines`]).
    pub lines: Option<Box<super::lines::LinesNode>>,
    /// The flow of the content of a cell of such a row, or of an item of such a container (see [`super::lanes`]).
    pub lane: Option<Box<super::lanes::LaneNode>>,
    /// The baselines that the last layout of the box has found, from the top of its border box. (Taffy does not find the last one
    /// of a block container: see [`UmbruchTree::last_baseline`].)
    pub baselines: Baselines,
    /// The room with nothing in it below the last line of a paragraph ([`InlineFormattingContext::blank_below`]).
    pub blank_below: f32,
    pub cache: Cache,
    pub layout: Layout,
}

/// Packs a Specs identity into the opaque key accepted by Taffy.
pub(super) fn node_id(entity: Entity) -> NodeId {
    let generation = u64::from(entity.r#gen().id() as u32);
    NodeId::from((generation << 32) | u64::from(entity.id()))
}

/// The effective Taffy relationship for parents whose children differ from the CSS box tree.
#[derive(Clone, Copy)]
pub(super) struct TaffyHierarchy;

/// Layout state in construction order. The sparse index translates entity-backed IDs to
/// dense slots, which also serve as the pagination kernel's local box references.
pub(super) struct LayoutNodes<'w> {
    pub hierarchy: Hierarchy<'w>,
    overrides: WriteHierarchy<'w, TaffyHierarchy>,
    dense: Vec<Node>,
    slots: Vec<Option<NonZeroU32>>,
}

impl<'w> LayoutNodes<'w> {
    pub(super) fn new(hierarchy: Hierarchy<'w>, mut overrides: WriteHierarchy<'w, TaffyHierarchy>) -> Self {
        overrides.clear();
        Self { hierarchy, overrides, dense: Vec::new(), slots: Vec::new() }
    }

    pub(super) fn has_child_override(&self, id: NodeId) -> bool {
        self.overrides.parent(self[id].entity).is_some()
    }

    fn sibling_links(&self, id: NodeId) -> SiblingLinks<'_, 'w> {
        if self.has_child_override(id) {
            SiblingLinks::Taffy(&self.overrides)
        } else {
            SiblingLinks::Css(&self.hierarchy)
        }
    }

    pub(super) fn children(&self, id: NodeId) -> ChildIter<'_, 'w> {
        let entity = self[id].entity;
        let links = self.sibling_links(id);
        let (front, back) = match links {
            SiblingLinks::Css(tree) => tree.parent(entity)
                .map_or((None, None), |parent| (parent.first_child(), parent.last_child())),
            SiblingLinks::Taffy(tree) => tree.parent(entity)
                .map_or((None, None), |parent| (parent.first_child(), parent.last_child())),
        };
        ChildIter::Ecs { links, front, back }
    }

    pub(super) fn child_count(&self, id: NodeId) -> usize {
        let entity = self[id].entity;
        if let Some(parent) = self.overrides.parent(entity) {
            parent.child_count()
        } else {
            self.hierarchy.parent(entity).map_or(0, |parent| parent.child_count())
        }
    }

    /// Records even an empty override, so an emptied parent does not fall back to its CSS children.
    pub(super) fn replace_children(&mut self, id: NodeId, children: impl IntoIterator<Item = NodeId>) {
        let entity = self[id].entity;
        self.overrides.ensure_parent(entity);
        self.overrides.clear_children(entity);
        for child in children {
            let child = self[child].entity;
            self.overrides.append_child(entity, child);
        }
        self[id].child_cursor.set(None);
    }

    pub(super) fn remove_child(&mut self, parent: NodeId, child: NodeId) {
        if self.has_child_override(parent) {
            let entity = self[child].entity;
            self.overrides.detach(entity);
            self[parent].child_cursor.set(None);
        } else {
            let children: Vec<_> = self.children(parent).filter(|&id| id != child).collect();
            self.replace_children(parent, children);
        }
    }

    fn push(&mut self, node: Node) -> NodeId {
        let entity_index = node.entity.id() as usize;
        if entity_index >= self.slots.len() {
            self.slots.resize(entity_index + 1, None);
        }
        let slot = &mut self.slots[entity_index];
        assert!(slot.is_none(), "entity already has a layout node");
        *slot = Some(NonZeroU32::new(u32::try_from(self.dense.len() + 1).expect("too many layout nodes")).unwrap());
        let id = node_id(node.entity);
        self.dense.push(node);
        id
    }

    fn find_slot(&self, id: NodeId) -> Option<usize> {
        let entity_index = u64::from(id) as u32 as usize;
        let slot = (self.slots.get(entity_index).copied().flatten()?.get() - 1) as usize;
        (node_id(self.dense[slot].entity) == id).then_some(slot)
    }

    pub(super) fn slot(&self, id: NodeId) -> usize {
        self.find_slot(id).expect("unknown layout node")
    }

    pub(super) fn len(&self) -> usize {
        self.dense.len()
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &Node> {
        self.dense.iter()
    }

    pub(super) fn ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.dense.iter().map(|node| node_id(node.entity))
    }

    pub(super) fn id_at(&self, slot: usize) -> NodeId {
        node_id(self.dense[slot].entity)
    }

    pub(super) fn box_ref(&self, id: NodeId) -> BoxRef {
        BoxRef(self.slot(id) as u32)
    }

    pub(super) fn id_for_box(&self, reference: BoxRef) -> NodeId {
        self.id_at(reference.0 as usize)
    }
}

impl Index<NodeId> for LayoutNodes<'_> {
    type Output = Node;

    fn index(&self, id: NodeId) -> &Node {
        &self.dense[self.slot(id)]
    }
}

impl IndexMut<NodeId> for LayoutNodes<'_> {
    fn index_mut(&mut self, id: NodeId) -> &mut Node {
        let slot = self.slot(id);
        &mut self.dense[slot]
    }
}

pub(super) struct UmbruchTree<'a, 'w> {
    pub nodes: LayoutNodes<'w>,
    pub computed_values: &'a ReadStorage<'w, ComputedValues>,
    pub inline_ctxs: &'a mut WriteStorage<'w, InlineFormattingContext>,
    /// The break points of the paragraphs of `inline_ctxs`.
    pub break_points: &'a mut crate::layout::inline::BreakPointStore,
    pub intrinsic_sizes: &'a mut WriteStorage<'w, IntrinsicSize>,
    pub images: &'a ReadStorage<'w, ImageBox>,
    pub canvases: &'a ReadStorage<'w, crate::layout::components::CanvasSize>,
    pub text_runs: &'a ReadStorage<'w, TextRun>,
    pub aligns: &'a ReadStorage<'w, crate::layout::components::VerticalAlignment>,
    pub static_anchors: &'a ReadStorage<'w, crate::layout::components::StaticAnchor>,
    pub labelled_controls: &'a ReadStorage<'w, crate::layout::components::LabelledControl>,
    pub table_spans: &'a ReadStorage<'w, TableCellSpan>,
    /// The `<col>` and `<colgroup>` elements of each table, in column order.
    pub table_columns: &'a ReadStorage<'w, TableColumns>,
    /// The line width to use for the `inline-block` boxes of an inline context if its width is
    /// not known when it is first measured.
    pub fallback_line_width: f32,
    /// Whether the document is being measured for the width it needs (a document that is
    /// cropped): the `inline-block` boxes are then laid out with no limit for a `MaxContent`
    /// width, which has no width to fall back to.
    pub measuring_max_content: bool,
    /// How many probes of intrinsic widths are laying out `inline-block` boxes: the boxes inside
    /// of those are laid out for the probe, and their widths are not settled by it.
    pub atom_probes: u32,
    /// Whether the document has floats beside the text.
    pub side_floats: bool,
    /// Whether there is a container that finds out how high the content of the boxes in it is (see [`super::limits`]).
    pub settles_heights: bool,
    /// Whether a box was laid out to find out its height, in the measurement that is being made: the boxes in it have
    /// other layouts than before.
    pub laid_out: bool,
    /// The paragraphs that a layout has moved below the floats, with the boxes that they are in, from the one that starts the
    /// formatting context.
    pub cleared: Vec<(NodeId, Vec<NodeId>)>,
    /// The page or the column that is laid out, if any: Taffy is shown its window.
    pub fragmentainer: Option<Rc<super::fragmentainer::Fragmentainer>>,
    /// The boxes that are laid out differently in the window.
    pub windowed: Vec<NodeId>,
    /// The lines of the paragraphs: by the box, the break that the lines start at and the width
    /// they are broken for.
    pub lines: LineCache,
    /// The flow of the document, once it is made: the columns are chosen from the flows of the
    /// containers in it.
    pub flow: Option<Rc<super::flow::Flow>>,
    /// The footnotes of the document, once the flow is known.
    pub notes: Rc<super::notes::Notes>,
    /// The height of the initial containing block of the galleys.
    pub icb_height: f32,
    /// The widths of the pages, each with the height of the lowest page that is as wide.
    pub lowest_pages: Vec<umbruch_paginate::PageSpec>,
    /// The floats beside the text (`float: left` or `right`) that are boxes of the flow.
    pub flow_floats: Vec<NodeId>,
    /// The ones of the flows of the cells of table rows, and the cells. A row that is not split is laid out as a
    /// whole, with them.
    pub lane_floats: Vec<(NodeId, NodeId)>,
    /// The flow that is laid out if there is no window ([`super::window::Span::scope`]): what is an item of it
    /// has no layout of its own there if it is a container that the paginator splits.
    pub layout_scope: Option<NodeId>,
    /// The ones of them that are taken out of the layout, with the `display` that they have.
    pub hidden: Vec<(NodeId, taffy::Display)>,
    /// The container with columns that is laid out as a plain block, to find the extents of its
    /// content for the width of a column (see [`super::subtree`]).
    pub plain_root: Option<NodeId>,
    /// The most lines more or fewer than the best breaking that the paragraphs may have (the pages
    /// choose, see `looseness`).
    pub paragraph_variants: u32,
    /// The ways to break paragraphs that the pages and the columns choose among.
    pub variants_config: umbruch_paginate::Variants,
    /// How many fragments of a container that end earlier than the one that fills the page the
    /// kernel is given (see `LayoutService::fragment`).
    pub earlier_fragments: u32,
}

// --- building the tree ---

impl<'a, 'w> UmbruchTree<'a, 'w> {
    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id]
    }

    pub(super) fn node_mut(&mut self, id: NodeId) -> &mut Node {
        &mut self.nodes[id]
    }

    /// The style of a box as an item of its parent: in the logical axes of the parent.
    pub(super) fn item_style(&self, id: NodeId) -> &taffy::Style {
        let node = self.node(id);
        node.window_item.as_deref().or(node.item_style.as_ref()).unwrap_or_else(|| self.active_style(id))
    }

    /// Finds the orthogonal flows in the tree below `id` (which is laid out in `parent`'s flow):
    /// a box whose flow is vertical in a horizontal one, or horizontal in a vertical one.
    /// The way that the paragraph in the box is broken on the page that is laid out (its number
    /// in the list of ways, 0 for the first), and the most lines more or fewer than the best
    /// breaking that the list has.
    pub(super) fn variant_of(&self, id: NodeId) -> (usize, u32) {
        let looseness = self.computed_values.get(self.node(id).entity).map_or(0, |style| style.page.looseness as u32);
        let way = self.fragmentainer.as_ref().and_then(|within| within.variants.get(&id)).copied().unwrap_or(0);
        (way, self.paragraph_variants.min(looseness))
    }

    /// Notes whether the document has floats beside the text (`float: left` and `right`), and which
    /// boxes have some in them.
    pub(super) fn link_floats(&mut self, id: NodeId) -> bool {
        let (mut holds, mut own) = (false, false);
        for child in self.nodes.children(id).collect::<Vec<_>>() {
            holds |= self.link_floats(child);
            let node = self.node(child);
            let same_context = node.own_floats && !node_is_out_of_flow(self, child) && !super::flow::starts_context(self, child);
            own |= node.style.float.is_floated() || same_context;
        }
        // (the lines of an `inline-block` box are beside the floats in it, and not beside others)
        for atom in self.node(id).atoms.clone() {
            self.link_floats(atom);
        }
        let node = self.node_mut(id);
        (node.holds_floats, node.own_floats) = (holds, own);
        let floated = self.node(id).style.float.is_floated();
        self.side_floats |= floated;
        holds || floated
    }

    /// Finds the tables, grids and flex containers without floats in them ([`Node::beyond_floats`]).
    pub(super) fn find_beyond_floats(&mut self, root: NodeId) {
        let mut pending = vec![root];
        while let Some(id) = pending.pop() {
            let node = self.node(id);
            let contains = node.content == Content::Table
                || matches!(node.style.display, taffy::Display::Grid | taffy::Display::Flex);
            if contains {
                let below = self.nodes_below(id);
                // (with the floats in the `inline-block` boxes of its lines, and without the container
                // if it is a float, which is not always shown)
                if !below.iter().any(|&below| self.node(below).style.float.is_floated()) {
                    below.into_iter().for_each(|below| self.node_mut(below).beyond_floats = true);
                    continue;
                }
            }
            pending.extend(self.nodes.children(id));
            pending.extend(self.node(id).atoms.iter().copied());
        }
    }

    /// Finds out what the floats take of the lines of the paragraphs in the block formatting
    /// context of `root`, from the layout that Taffy has just made of it: Taffy places the floats
    /// and the paragraphs, and a paragraph is as high as its lines, which depend on how wide the
    /// room beside the floats is at their height. If a paragraph has another shape than it was
    /// laid out for, the caches of the context are cleared, and the context needs a new layout.
    pub(super) fn refine_float_shapes(&mut self, root: NodeId, first_pass: bool) -> bool {
        struct Collected {
            // the margin boxes of the floats
            floats: Vec<FloatBeside>,
            // the content boxes of the paragraphs: (node, left, top, width), the boxes
            // between the paragraph and the root of the context, and the number of the floats that
            // are in front of it in the document
            paragraphs: Vec<(NodeId, f32, f32, f32, Vec<NodeId>, usize)>,
            path: Vec<NodeId>,
            // every box of the context that Taffy placed beside the floats
            visited: Vec<NodeId>,
            // a float whose width is `stretch`
            stretched: bool,
        }
        fn collect(tree: &UmbruchTree<'_, '_>, id: NodeId, x: f32, y: f32, out: &mut Collected) {
            out.path.push(id);
            out.visited.push(id);
            // (only what the window shows: a float that is on another page does not shape the lines
            // of this one, whatever it has in the layout of the whole document)
            for child in tree.window_children(id).collect::<Vec<_>>() {
                let node = tree.node(child);
                let layout = &node.layout;
                // (the root of the context is mirrored when its layout is done)
                let (inside, margin_left, margin_right) = if out.path.len() == 1 {
                    (layout.location.x, layout.margin.left, layout.margin.right)
                } else {
                    tree.unmirrored(id, child)
                };
                let (left, top) = (x + inside, y + layout.location.y);
                if node.style.display == taffy::Display::None || node.style.position.is_out_of_flow() {
                    continue;
                }
                if node.style.float.is_floated() {
                    out.stretched |= node.style.size.width.is_stretch();
                    out.floats.push(FloatBeside {
                        left: left - margin_left,
                        right: left + layout.size.width + margin_right,
                        top: top - layout.margin.top,
                        bottom: top + layout.size.height + layout.margin.bottom,
                        at_left: node.style.float == taffy::Float::Left,
                    });
                    continue;
                }
                match node.content {
                    Content::Inline => {
                        let inset_left = layout.border.left + layout.padding.left;
                        let inset_top = layout.border.top + layout.padding.top;
                        let width = layout.size.width
                            - inset_left
                            - layout.border.right
                            - layout.padding.right;
                        out.visited.push(child);
                        out.paragraphs.push((child, left + inset_left, top + inset_top, width, out.path.clone(), out.floats.len()));
                    }
                    Content::Blocks
                        if node.style.display == taffy::Display::Block
                            && node.columns.is_none()
                            && !node.orthogonal
                            && !node.style.overflow.x.is_scroll_container()
                            && !node.style.overflow.y.is_scroll_container()
                            && !node.style.contain.establishes_independent_formatting_context() =>
                    {
                        collect(tree, child, left, top, out)
                    }
                    _ => {}
                }
            }
            out.path.pop();
        }
        let mut out = Collected { floats: vec![], paragraphs: vec![], path: vec![], visited: vec![], stretched: false };
        collect(self, root, 0.0, 0.0, &mut out);
        let mut dirty: Vec<NodeId> = vec![];
        for (id, left, top, width, path, floats) in &out.paragraphs {
            let (id, left, top, width) = (*id, *left, *top, *width);
            let entity = self.node(id).entity;
            let strut = self.inline_ctxs.get(entity).map_or(0.0, |ifc| ifc.strut.0.to_px() + ifc.strut.1.to_px());
            // (the floats beside the paragraph, with its content box at the origin: a float that is
            // not beside it at all does not narrow its lines, nor does one that is behind it in the
            // document: CSS 2, 9.5.1, rules 5 and 6)
            let beside: Vec<FloatBeside> = out.floats[..*floats]
                .iter()
                .map(|&float| FloatBeside {
                    left: float.left - left,
                    right: float.right - left,
                    top: float.top - top,
                    bottom: float.bottom - top,
                    ..float
                })
                .filter(|float| float.right > 0.0 && float.left < width && float.bottom > 0.0)
                .collect();
            let shape = if strut > 0.0 { shape_beside(&beside, width, f32::INFINITY, strut, self.node(path[path.len() - 1]).mirror_rtl) } else { vec![] };
            // A first line that does not fit beside the floats moves below them (CSS 2 9.5):
            // the paragraph is cleared, as far as the floats reach.
            if let Some(first) = shape.first() {
                let first_piece =
                    self.inline_ctxs.get(entity).map_or(0.0, |ifc| ifc.view(self.break_points).first_piece_width().to_px());
                if self.node(id).float_clear.is_none()
                    && first_piece > width - first.reduction.to_px() + 0.01
                    && first_piece <= width + 0.01
                {
                    self.clear_floats(id);
                    self.cleared.push((id, path.clone()));
                    dirty.push(id);
                    dirty.extend_from_slice(path);
                }
            }
            if self.node(id).float_shape != shape {
                self.node_mut(id).float_shape = shape;
                dirty.push(id);
                dirty.extend_from_slice(path);
            }
        }
        // (what Taffy placed beside the floats depends on where they are: the whole context is
        // laid out again)
        // (a stretched float is first sized before the floats beside it are placed: once more)
        let redo = first_pass && out.stretched;
        if !dirty.is_empty() || redo {
            for &id in &out.visited {
                self.node_mut(id).forget();
            }
        }
        !dirty.is_empty() || redo
    }

    pub(super) fn mark_orthogonal(&mut self, id: NodeId, parent: Flow) {
        let flow = self.node(id).flow;
        if flow.is_vertical() != parent.is_vertical() {
            let entity = self.node(id).entity;
            let item = self
                .computed_values
                .get(entity)
                .map(|style| taffy_style_in(style, parent));
            let node = self.node_mut(id);
            node.orthogonal = true;
            node.item_style = item;
            if let (true, Some(style)) = (node.is_item, node.item_style.as_mut()) {
                (style.float, style.clear) = (taffy::Float::None, taffy::Clear::None);
            }
            let (justify, align) = node.resolved_self;
            if let Some(style) = node.item_style.as_mut() {
                if let Some(value) = justify {
                    style.justify_self = super::style::self_alignment(value);
                }
                if let Some(value) = align {
                    style.align_self = super::style::self_alignment(value);
                }
            }
        }
        for child in self.nodes.children(id).collect::<Vec<_>>() {
            self.mark_orthogonal(child, flow);
        }
        // the `inline-block` boxes of the lines of the box
        for atom in self.node(id).atoms.clone() {
            self.mark_orthogonal(atom, flow);
        }
    }

    pub(super) fn new_node(&mut self, entity: Entity, content: Content) -> NodeId {
        let flow = self
            .computed_values
            .get(entity)
            .map_or(Flow::default(), |style| Flow::from(style.text.writing_mode));
        let style = self
            .computed_values
            .get(entity)
            .map(|style| taffy_style_in(style, flow))
            .unwrap_or_default();
        let limits = self.computed_values.get(entity).and_then(|style| Limits::of(style, flow));
        self.nodes.push(Node {
            entity,
            style,
            flow,
            orthogonal: false,
            item_style: None,
            resolved_self: (None, None),
            content,
            limits,
            holds_limits: false,
            holds_fits: false,
            percent_height: None,
            table_cell_height_is_indefinite: false,
            scrolls_in_cell: false,
            child_cursor: Cell::new(None),
            atoms: vec![],
            atoms_done: false,
            hoisted: vec![],
            atom_oof: vec![],
            table: None,
            grid_tracks: None,
            detailed: taffy::DetailedLayoutInfo::None,
            mirror_rtl: false,
            mirrored_oof: false,
            pinned_from: vec![],
            content_shift: 0.0,
            collapsed: None,
            span: None,
            window_style: None,
            window_item: None,
            windowed: Windowed::No,
            drops_margins: (false, false),
            window_cache: None,
            measured: None,
            float_shape: vec![],
            float_clear: None,
            float_width: None,
            float_gap: None,
            holds_floats: false,
            own_floats: false,
            laid_out_in: None,
            baselines: Baselines::NONE,
            blank_below: 0.0,
            beyond_floats: false,
            shape: vec![],
            atoms_before: None,
            columns: None,
            is_item: false,
            rows: None,
            lines: None,
            lane: None,
            cache: Cache::new(),
            layout: Layout::new(),
        })
    }

    /// Prepares layout state for an ECS box and its descendants.
    pub fn prepare_box(&mut self, entity: Entity) -> NodeId {
        let id = self.new_node(entity, Content::Blocks);
        let parent = self.nodes.hierarchy.parent(entity);
        let mut next = parent.and_then(|parent| parent.first_child());
        while let Some(child) = next {
            next = self.nodes.hierarchy.child(child).and_then(|links| links.next_sibling());
            self.prepare_box(child);
        }

        if self.inline_ctxs.contains(entity) || parent.is_none() {
            self.make_leaf(id);
        }
        if self.computed_values.get(entity).is_some_and(|style| style.box_.display.is_table()) {
            self.build_table(id);
        }
        self.apply_order(id);
        self.resolve_self_alignment(id);
        self.prepare_right_to_left(id);
        id
    }

    /// Puts the items of a flex or grid container in the order that `order` gives them: the items
    /// with a smaller `order` come first, those with the same one stay in document order. (The
    /// out-of-flow children are no items and stay where they are.)
    fn apply_order(&mut self, id: NodeId) {
        let is_container = self
            .computed_values
            .get(self.node(id).entity)
            .is_some_and(|style| style.box_.display.is_flex_or_grid());
        if !is_container {
            return;
        }
        // (https://www.w3.org/TR/css-flexbox-1/#flex-containers: `float` and `clear` do nothing to an item)
        let container = &self.node(id).style;
        let column = container.display == taffy::Display::Flex && !super::lines::is_row(container.flex_direction);
        let align = container.align_items;
        let vertical = self.node(id).flow.is_vertical();
        for child in self.nodes.children(id).collect::<Vec<_>>() {
            let node = self.node_mut(child);
            // An orthogonal item has its own axes. Its basis is along the
            // parent's main axis, not the height of its rows.
            if node.flow.is_vertical() == vertical {
                node.table_item(column, align);
            }
            node.is_item = true;
            (node.style.float, node.style.clear) = (taffy::Float::None, taffy::Clear::None);
        }
        let order = |tree: &Self, child: NodeId| {
            tree.computed_values.get(tree.node(child).entity).map_or(0, |style| style.layout.order)
        };
        let in_flow = |child| !self.node(child).style.position.is_out_of_flow();
        if self.nodes.children(id).filter(|&child| in_flow(child)).map(|child| order(self, child)).is_sorted() {
            return;
        }
        let children: Vec<_> = self.nodes.children(id).collect();
        let slots: Vec<usize> = (0..children.len()).filter(|&index| in_flow(children[index])).collect();
        let mut items: Vec<NodeId> = slots.iter().map(|&index| children[index]).collect();
        items.sort_by_key(|&item| order(self, item));
        let mut children = children;
        for (&slot, item) in slots.iter().zip(items) {
            children[slot] = item;
        }
        self.nodes.replace_children(id, children);
    }

    /// Resolves `left`, `right`, `self-start` and `self-end` of `justify-self` and `align-self`
    /// of the children of a flex or grid container: they depend on the writing mode and the
    /// direction of the container and the child, and become `start` or `end` of the container.
    fn resolve_self_alignment(&mut self, id: NodeId) {
        use crate::style::properties::specified::{Direction, SelfAlignment};
        use crate::style::properties::computed::ComputedValues;
        let Some(container) = self.computed_values.get(self.node(id).entity) else { return };
        // (a block container aligns its children in the inline axis only, with `justify-self`;
        // the boxes that it is the containing block of can use both)
        let flex_or_grid = container.box_.display.is_flex_or_grid();
        #[derive(PartialEq, Clone, Copy)]
        enum Side { Left, Right, Top, Bottom }
        let side = |style: &ComputedValues, inline: bool| -> Side {
            let flow = Flow::from(style.text.writing_mode);
            let rtl = style.text.direction == Direction::Rtl;
            match (flow, inline) {
                (Flow::HorizontalTb, true) => if rtl { Side::Right } else { Side::Left },
                (Flow::HorizontalTb, false) => Side::Top,
                (_, true) => if rtl { Side::Bottom } else { Side::Top },
                (Flow::VerticalRl, false) => Side::Right,
                (_, false) => Side::Left,
            }
        };
        let container_flow = Flow::from(container.text.writing_mode);
        let container_rtl = container.text.direction == Direction::Rtl;
        let container_inline = side(container, true);
        let container_block = side(container, false);
        let mut updates = vec![];
        for child in self.nodes.children(id) {
            let Some(style) = self.computed_values.get(self.node(child).entity) else { continue };
            let same_orientation = Flow::from(style.text.writing_mode).is_vertical() == container_flow.is_vertical();
            let resolve = |value: SelfAlignment, justify: bool| -> Option<SelfAlignment> {
                let (container_start, own_start) = if justify {
                    (container_inline, side(style, same_orientation))
                } else {
                    (container_block, side(style, !same_orientation))
                };
                Some(match value {
                    SelfAlignment::SelfStart => if container_start == own_start { SelfAlignment::Start } else { SelfAlignment::End },
                    SelfAlignment::SelfEnd => if container_start == own_start { SelfAlignment::End } else { SelfAlignment::Start },
                    // only in a horizontal inline axis; elsewhere they behave as `start`
                    SelfAlignment::Left | SelfAlignment::Right if !justify => return None,
                    SelfAlignment::Left | SelfAlignment::Right => {
                        let left = value == SelfAlignment::Left;
                        if container_flow.is_vertical() {
                            // (the inline axis is not horizontal: the sides count as the
                            // start and the end of the axis)
                            if left { SelfAlignment::Start } else { SelfAlignment::End }
                        } else if left != container_rtl {
                            SelfAlignment::Start
                        } else {
                            SelfAlignment::End
                        }
                    }
                    _ => return None,
                })
            };
            let mut justify = resolve(style.layout.justify_self, true);
            // In a vertical flow with `direction: rtl` the inline axis runs upwards: `start` is at
            // the bottom (the sides that `resolve` gave are physical already).
            if !flex_or_grid && container_flow.is_vertical() && container_rtl {
                let flip = |value: SelfAlignment| match value {
                    SelfAlignment::Start => SelfAlignment::End,
                    SelfAlignment::End => SelfAlignment::Start,
                    value => value,
                };
                justify = match style.layout.justify_self {
                    SelfAlignment::Start | SelfAlignment::End => Some(flip(style.layout.justify_self)),
                    SelfAlignment::LastBaseline(_) => Some(SelfAlignment::Start),
                    SelfAlignment::Baseline | SelfAlignment::FirstBaseline(_) if self.node(child).style.position.is_out_of_flow() => Some(SelfAlignment::End),
                    SelfAlignment::SelfStart | SelfAlignment::SelfEnd => justify.map(flip),
                    _ => justify,
                };
            }
            let align = if flex_or_grid || self.node(child).style.position.is_out_of_flow() { resolve(style.layout.align_self, false) } else { None };
            if justify.is_some() || align.is_some() {
                updates.push((child, justify, align));
            }
        }
        for (child, justify, align) in updates {
            let node = self.node_mut(child);
            node.resolved_self = (justify, align);
            for style in std::iter::once(&mut node.style).chain(node.item_style.iter_mut()) {
                if let Some(value) = justify {
                    style.justify_self = super::style::self_alignment(value);
                }
                if let Some(value) = align {
                    style.align_self = super::style::self_alignment(value);
                }
            }
        }
    }

    /// Prepares a right-to-left box with block-level children (a block, flex or grid container,
    /// or a table) for being mirrored after layout: margins are physical, so the left and right
    /// margins of its in-flow children are swapped, to end up on the correct side again when the
    /// layout is mirrored.
    ///
    /// For a block container, the mirroring puts a block narrower than the container at its
    /// right edge, as CSS 2 resolves over-constrained margins in right-to-left containers.
    /// The sides of floats and of `clear` are physical, too, and are swapped as well.
    fn prepare_right_to_left(&mut self, id: NodeId) {
        let node = self.node(id);
        let rtl = self.computed_values.get(node.entity).is_some_and(|style| {
            style.text.direction == crate::style::properties::specified::Direction::Rtl
        });
        // (the children of the inline content of a box are out-of-flow boxes)
        let has_block_children = matches!(node.content, Content::Blocks | Content::Table)
            || (node.content == Content::Inline && self.nodes.children(id).next().is_some());
        // in a vertical flow, `direction` would run the lines upwards, which is not supported
        if !rtl || !has_block_children || node.flow.is_vertical() {
            return;
        }
        self.node_mut(id).mirror_rtl = true;
        let container_positioned = self.node(id).style.position != taffy::Position::Static;
        for child in self.nodes.children(id).collect::<Vec<_>>() {
            let node = self.node_mut(child);
            let style = &mut node.style;
            if style.position.is_out_of_flow() {
                // The box is laid out left to right and mirrored with its containing block (see
                // `mirror_hoisted`), so what is physical swaps sides. Its grid area and its
                // static position are logical and need no change. That only works when the
                // container is the containing block of the box; otherwise it is laid out as
                // before, in the frame of the box that is.
                if container_positioned && style.position == taffy::Position::Absolute {
                    std::mem::swap(&mut style.margin.left, &mut style.margin.right);
                    std::mem::swap(&mut style.inset.left, &mut style.inset.right);
                    node.mirrored_oof = true;
                }
                continue;
            }
            std::mem::swap(&mut style.margin.left, &mut style.margin.right);
            style.float = match style.float {
                taffy::Float::Left => taffy::Float::Right,
                taffy::Float::Right => taffy::Float::Left,
                other => other,
            };
            style.clear = match style.clear {
                taffy::Clear::Left => taffy::Clear::Right,
                taffy::Clear::Right => taffy::Clear::Left,
                other => other,
            };
            // the offset of a relatively positioned box is mirrored with the layout, too
            if style.position == taffy::Position::Relative {
                std::mem::swap(&mut style.inset.left, &mut style.inset.right);
            }
        }
    }

    /// Mirrors the in-flow children of a right-to-left container (see `Node::mirror_rtl`) in its
    /// content box, so that the first column or flex item is at the right. `width` is the width
    /// of the border box of the container and `parent_width` the width that percentages of its
    /// padding refer to.
    ///
    /// This is called right after the container is laid out, before its parent stores its
    /// layout, so the border and padding are resolved from the style.
    pub(super) fn mirror_children(&mut self, id: NodeId, width: f32, parent_width: Option<f32>) {
        if !self.node(id).mirror_rtl {
            return;
        }
        let style = &self.node(id).style;
        let resolve = |lp: taffy::style::LengthPercentage| {
            let raw = lp.into_raw();
            if raw.tag() == taffy::CompactLength::LENGTH_TAG {
                raw.value()
            } else if raw.tag() == taffy::CompactLength::PERCENT_TAG {
                raw.value() * parent_width.unwrap_or(0.0)
            } else {
                0.0
            }
        };
        let content_left = resolve(style.border.left) + resolve(style.padding.left);
        let content_right = width - resolve(style.border.right) - resolve(style.padding.right);
        for child in self.window_children(id).collect::<Vec<_>>() {
            let node = self.node_mut(child);
            if node.style.position.is_out_of_flow()
                || node.style.display == taffy::Display::None
            {
                continue;
            }
            let x = node.layout.location.x;
            node.layout.location.x = content_left + content_right - x - node.layout.size.width;
            // the margins were swapped for the layout (`prepare_right_to_left`): the used values
            // are the ones of the sides that they are on now
            let margin = &mut node.layout.margin;
            std::mem::swap(&mut margin.left, &mut margin.right);
        }
    }

    /// Where Taffy has placed the left border edge of a child of `id`, and the margins that it had at the
    /// left and at the right, before `id` was mirrored (if it is).
    pub(super) fn unmirrored(&self, id: NodeId, child: NodeId) -> (f32, f32, f32) {
        let (around, layout) = (&self.node(id).layout, &self.node(child).layout);
        if !self.node(id).mirror_rtl {
            return (layout.location.x, layout.margin.left, layout.margin.right);
        }
        let left = around.border.left + around.padding.left;
        let right = around.size.width - around.border.right - around.padding.right;
        (left + right - layout.location.x - layout.size.width, layout.margin.right, layout.margin.left)
    }

    /// Mirrors the out-of-flow boxes that a right-to-left container is the containing block of
    /// and that were prepared for it (see `Node::mirrored_oof`) in its padding box.
    pub(super) fn mirror_hoisted(&mut self, id: NodeId, width: f32) {
        if !self.node(id).mirror_rtl {
            return;
        }
        let style = &self.node(id).style;
        let border = |lp: taffy::style::LengthPercentage| {
            let raw = lp.into_raw();
            if raw.tag() == taffy::CompactLength::LENGTH_TAG { raw.value() } else { 0.0 }
        };
        let left = border(style.border.left);
        let right = width - border(style.border.right);
        for child in self.node(id).hoisted.clone() {
            let node = self.node_mut(child);
            if !node.mirrored_oof {
                continue;
            }
            node.layout.location.x = left + right - node.layout.location.x - node.layout.size.width;
            let margin = &mut node.layout.margin;
            std::mem::swap(&mut margin.left, &mut margin.right);
        }
    }

    /// Sets up the sizing of a replaced box or imports the atomic boxes measured in its lines.
    fn make_leaf(&mut self, id: NodeId) {
        let entity = self.node(id).entity;
        let Some(ifc) = self.inline_ctxs.get(entity) else {
            // A box with an intrinsic size (such as a `<math>` element) is sized like a replaced
            // element: an `auto` width is its intrinsic width instead of the container's width.
            let image = self.images.get(entity).map(|image| (image.width, image.height));
            // a `<canvas>` has the ratio of its size, like an image
            let canvas = self.canvases.get(entity).map(|canvas| (canvas.width, canvas.height));
            let ratioless = self.canvases.get(entity).is_some_and(|canvas| canvas.ratioless);
            let replaced = image.is_some()
                || canvas.is_some()
                || self.intrinsic_sizes.get(entity).is_some();
            let image = image.or(canvas);
            // `aspect-ratio: auto` (also `auto <ratio>`) leaves the ratio of an image to the image
            let natural_ratio = self
                .computed_values
                .get(entity)
                .is_none_or(|style| style.box_.aspect_ratio.auto);
            let node = self.node_mut(id);
            if image.is_some() && natural_ratio {
                node.style.aspect_ratio = None;
            }
            node.content = Content::Replaced;
            node.style.item_is_replaced = replaced;
            // An image keeps its proportions when only one of its sides is given.
            // (when both are given, the ratio has nothing to do: it would only raise the minimum
            // size that an `auto` minimum takes from it)
            // With nothing but the size of the image, the ratio would only be applied to the
            // border box, which has the padding and border in one axis only: a box that is wider
            // by the padding on the right would be taller by it too.
            // A length for one side of a content box gives the other side directly: taffy
            // would apply the ratio to the border box.
            if let Some((width, height)) = image.filter(|&(w, h)| w > 0.0 && h > 0.0 && !ratioless) {
                // (with limits, the proportions are kept by `compute_replaced_layout`)
                let unlimited = node.limits.is_none()
                    && node.style.min_size.width.is_auto()
                    && node.style.min_size.height.is_auto()
                    && node.style.max_size.width.is_auto()
                    && node.style.max_size.height.is_auto();
                if natural_ratio
                    && unlimited
                    && node.style.box_sizing == taffy::BoxSizing::ContentBox
                    && !node.flow.is_vertical()
                {
                    let length = |dimension: taffy::Dimension| {
                        let raw = dimension.into_raw();
                        (raw.tag() == taffy::CompactLength::LENGTH_TAG).then(|| raw.value())
                    };
                    let (known_width, known_height) =
                        (length(node.style.size.width), length(node.style.size.height));
                    let (inline, block) = node.flow.swap((width, height));
                    match (known_width, known_height) {
                        (Some(w), None) if node.style.size.height.is_auto() => {
                            node.style.size.height = taffy::Dimension::length(w * block / inline);
                        }
                        (None, Some(h)) if node.style.size.width.is_auto() => {
                            node.style.size.width = taffy::Dimension::length(h * inline / block);
                        }
                        _ => {}
                    }
                }
            }
            let sizes_given = !node.style.size.width.is_auto() && !node.style.size.height.is_auto();
            let constrained = !node.style.size.width.is_auto()
                || !node.style.size.height.is_auto()
                || !node.style.min_size.width.is_auto()
                || !node.style.min_size.height.is_auto()
                || !node.style.max_size.width.is_auto()
                || !node.style.max_size.height.is_auto()
                || node.limits.is_some();
            let nonzero = |lp: taffy::style::LengthPercentage| {
                let raw = lp.into_raw();
                raw.tag() != taffy::CompactLength::LENGTH_TAG || raw.value() != 0.0
            };
            let has_edges = [node.style.padding, node.style.border].iter().any(|edges| {
                [edges.left, edges.right, edges.top, edges.bottom].into_iter().any(nonzero)
            });
            if let Some((width, height)) = image
                .filter(|&(w, h)| w > 0.0 && h > 0.0)
                .filter(|_| natural_ratio && !ratioless && !sizes_given && (constrained || !has_edges))
            {
                // the ratio of the logical sides: turned around in a vertical flow
                let (inline, block) = node.flow.swap((width, height));
                node.style.aspect_ratio = Some(inline / block);
            }
            return;
        };
        let atoms: Vec<Entity> = ifc.atom_offsets.iter().map(|&(atom, _)| atom).collect();
        self.node_mut(id).content = Content::Inline;
        for atom in atoms {
            let atom_id = self.prepare_box(atom);
            self.node_mut(id).atoms.push(atom_id);
        }
    }
}

// --- layout of the leaves ---

/// How often a block formatting context is laid out again for the room that its floats leave.
const MAX_FLOAT_PASSES: usize = 6;

/// Whether Taffy asks how narrow or how wide a box can be.
fn is_width_probe(inputs: &LayoutInput) -> bool {
    inputs.known_dimensions.width.is_none() && !matches!(inputs.available_space.width, AvailableSpace::Definite(_))
}

/// The value of a `calc()` of a Taffy style, with percentages of `basis`: the pointers are those
/// of [`Calc::as_ptr`], from `style::length_percentage`.
pub(super) fn calc(val: taffy::CalcHandle, basis: f32) -> f32 {
    // SAFETY: umbruch gives Taffy no other `calc()` pointers, and calculations are never freed
    PixelLength(unsafe { Calc::from_ptr(val.ptr()) }.resolve(basis)).to_px()
}

impl UmbruchTree<'_, '_> {
    /// Lays out the `inline-block` boxes of an inline context, once, and tells the context their
    /// widths, which it needs to break lines.
    fn ensure_atoms(&mut self, id: NodeId, inputs: &LayoutInput) {
        // A probe of the intrinsic widths lays the boxes out for the room it is given, which is
        // none for min-content, but does not settle their widths: the layout does.
        let own_probe = is_width_probe(inputs);
        let probe = own_probe || self.atom_probes > 0;
        if self.node(id).atoms_done {
            return;
        }
        self.node_mut(id).atoms_done = !probe;
        // the widths of an earlier probe are taken back: the paragraph gets those of this one
        if let Some(before) = self.node_mut(id).atoms_before.take() {
            let entity = self.node(id).entity;
            if let Some(slot) = self.inline_ctxs.get_mut(entity) {
                before.0.restore(slot, self.break_points);
            }
        }
        let atoms = self.node(id).atoms.clone();
        if atoms.is_empty() {
            return;
        }
        let style = &self.node(id).style;
        let parent_width = inputs.parent_size.width;
        let inline_extras = (style.padding.resolve_or_zero(parent_width, calc)
            + style.border.resolve_or_zero(parent_width, calc))
        .horizontal_axis_sum();
        // (large, not infinite: the widths are added and subtracted)
        const UNBOUNDED: f32 = 1.0e7;
        let available = match inputs.available_space.width {
            AvailableSpace::MaxContent if self.measuring_max_content => Some(UNBOUNDED),
            other => other.into_option(),
        };
        // (a box that is as wide as its content or as its style says is no wider than it lets it be)
        let sum = if style.box_sizing == taffy::BoxSizing::ContentBox { inline_extras } else { 0.0 };
        let resolve = |limit: taffy::LengthPercentageAuto| limit.maybe_resolve(parent_width, calc).map(|width| width + sum);
        let (min, max) = (resolve(style.min_size.width), resolve(style.max_size.width));
        let own = style.size.width.maybe_resolve(parent_width, calc).map(|width| width + sum);
        let line_width = inputs
            .known_dimensions
            .width
            .or(own.or(available).filter(|_| inputs.sizing_mode == SizingMode::InherentSize).maybe_clamp(min, max))
            .or(available)
            .map(|width| width - inline_extras)
            // a min-content probe offers no room: the boxes on the lines are as narrow as they
            // can be, and their percentages (`max-width: 100%` on an image) resolve to zero
            .or(matches!(inputs.available_space.width, AvailableSpace::MinContent).then_some(0.0))
            .unwrap_or(self.fallback_line_width)
            .max(0.0);

        // the height of the content box that percentage heights of the boxes on the lines refer
        // to, if the box has a definite height
        let style = &self.node(id).style;
        let height_extras = (style.padding.resolve_or_zero(parent_width, calc)
            + style.border.resolve_or_zero(parent_width, calc))
        .vertical_axis_sum();
        let containing_height = inputs
            .known_dimensions
            .height
            .or_else(|| style.size.height.maybe_resolve(inputs.parent_size.height, calc))
            .filter(|_| self.node(id).percent_height.is_none())
            .map(|height| {
                if style.box_sizing == taffy::BoxSizing::BorderBox || inputs.known_dimensions.height.is_some() {
                    height - height_extras
                } else {
                    height
                }
                .max(0.0)
            })
            .or(self.node(id).percent_height);
        let entity = self.node(id).entity;
        if let Some(ifc) = self.inline_ctxs.get(entity) {
            let copy = crate::layout::inline::ParagraphCopy::of(ifc, self.break_points);
            self.node_mut(id).atoms_before = Some(Box::new((copy, line_width, containing_height)));
        }
        self.atom_probes += u32::from(own_probe);
        for &atom in &atoms {
            self.layout_atom(atom, line_width, containing_height);
        }
        self.atom_probes -= u32::from(own_probe);

        let widths = atoms
            .iter()
            .filter_map(|&atom| {
                let atom_entity = self.node(atom).entity;
                Some((atom_entity, self.intrinsic_sizes.get(atom_entity)?.width()?))
            })
            .collect();
        if let Some(ifc) = self.inline_ctxs.get_mut(entity) {
            ifc.apply_atom_widths(self.break_points, &widths);
        }
    }

    /// Measures a paragraph whose `inline-block` boxes have their widths from a layout. The narrowest and the widest
    /// that it can be do not depend on them: the paragraph is measured as it was before, and is what it is now again
    /// afterwards, with the lines that pages already have of it.
    fn probe_again(&mut self, id: NodeId, inputs: LayoutInput) -> LayoutOutput {
        let entity = self.node(id).entity;
        let now = self.inline_ctxs.get(entity).map(|ifc| crate::layout::inline::ParagraphCopy::of(ifc, self.break_points));
        let before = self.node(id).atoms_before.clone();
        // (the lines that are kept are the ones for the widths that the boxes have now)
        let lines = std::mem::take(&mut self.lines);
        self.node_mut(id).atoms_done = false;
        let output = self.compute_inline_layout(id, inputs);
        self.lines = lines;
        if let (Some(now), Some(slot)) = (now, self.inline_ctxs.get_mut(entity)) {
            now.restore(slot, self.break_points);
        }
        let layout = before.as_deref().map(|&(_, line_width, containing_height)| (line_width, containing_height));
        let node = self.node_mut(id);
        (node.atoms_done, node.atoms_before) = (true, before);
        for atom in node.atoms.clone() {
            if let Some((line_width, containing_height)) = layout {
                self.layout_atom(atom, line_width, containing_height);
            }
        }
        output
    }

    /// Lays out an `inline-block` box for a line of the given width and stores the size of its
    /// margin box and its baseline as its [`IntrinsicSize`].
    ///
    /// https://www.w3.org/TR/CSS22/visudet.html#inlineblock-width
    pub(super) fn layout_atom(&mut self, atom: NodeId, line_width: f32, containing_height: Option<f32>) {
        let style = self.item_style(atom);
        // `auto` margins are 0
        let margin = style.margin.resolve_or_zero(Some(line_width), calc);
        let available = (line_width - margin.horizontal_axis_sum()).max(0.0);
        let keyword = style.size.width.into_raw().tag();
        let width_is_auto = style.size.width.is_auto();

        let parent_size = Size {
            width: Some(line_width),
            height: containing_height,
        };
        let size_input = |available_width| LayoutInput {
            run_mode: RunMode::ComputeSize,
            sizing_mode: SizingMode::InherentSize,
            axis: RequestedAxis::Horizontal,
            known_dimensions: Size::NONE,
            known_dimensions_are_definite: Size {
                width: true,
                height: true,
            },
            parent_size,
            available_space: Size {
                width: available_width,
                height: AvailableSpace::MaxContent,
            },
            vertical_margins_are_collapsible: Line::FALSE,
        };
        // (a replaced box with a ratio but no size of its own fills the line, CSS 2.1 10.3.4)
        let image = self.images.get(self.node(atom).entity);
        let ratio_only = image.is_some_and(|image| image.ratio_only);
        let is_image = image.is_some();
        // (the sizing keywords are resolved by the parent of a box, which is not Taffy here; the
        // size of an image does not depend on the room)
        let measure = |tree: &mut Self, space| tree.compute_child_layout(atom, size_input(space)).size.width;
        let width = match keyword {
            _ if width_is_auto && ratio_only => Some(available),
            taffy::CompactLength::STRETCH_TAG => Some(available),
            taffy::CompactLength::MIN_CONTENT_TAG if !is_image => Some(measure(self, AvailableSpace::MinContent)),
            taffy::CompactLength::MAX_CONTENT_TAG if !is_image => Some(measure(self, AvailableSpace::MaxContent)),
            taffy::CompactLength::FIT_CONTENT_KEYWORD_TAG if is_image => None,
            _ if width_is_auto || keyword == taffy::CompactLength::FIT_CONTENT_KEYWORD_TAG => {
                let min = measure(self, AvailableSpace::MinContent);
                let max = measure(self, AvailableSpace::MaxContent);
                Some(shrink_to_fit(PixelLength(min), PixelLength(max), PixelLength(available)).to_px())
            }
            _ => None,
        };

        let output = self.compute_child_layout(
            atom,
            LayoutInput {
                run_mode: RunMode::PerformLayout,
                axis: RequestedAxis::Both,
                known_dimensions: Size {
                    width,
                    height: None,
                },
                available_space: Size {
                    width: AvailableSpace::Definite(available),
                    height: AvailableSpace::MaxContent,
                },
                ..size_input(AvailableSpace::Definite(available))
            },
        );
        // (the boxes that the inline-block is not the containing block of are laid out by the
        // nearest ancestor that is one: the box of the line passes them on)
        self.node_mut(atom).atom_oof = output.oof_candidates.as_slice().to_vec();

        let style = self.item_style(atom);
        let layout = Layout {
            location: Point {
                x: margin.left,
                y: margin.top,
            },
            size: output.size,
            border: style.border.resolve_or_zero(Some(line_width), calc),
            padding: style.padding.resolve_or_zero(Some(line_width), calc),
            margin,
            ..Layout::new()
        };
        self.node_mut(atom).layout = layout;

        let total_width = output.size.width + margin.horizontal_axis_sum();
        let total_height = output.size.height + margin.vertical_axis_sum();
        // (the bottom margin edge if there is none)
        let baseline = self.atom_baseline(atom).map_or(total_height, |baseline| baseline + margin.top);
        let entity = self.node(atom).entity;
        let _ = self.intrinsic_sizes.insert(
            entity,
            IntrinsicSize::SizeWithBaseline {
                width: PixelLength(total_width),
                height: PixelLength(total_height),
                baseline: PixelLength(baseline),
            },
        );
    }

    /// The baseline that an inline-level box is aligned with on its line, from the top of its border box: the first one of a
    /// table and of a flex or grid container, and the last one of an `inline-block` (`baseline-source: auto`, CSS Inline 3, 4.2.2).
    fn atom_baseline(&self, atom: NodeId) -> Option<f32> {
        let node = self.node(atom);
        if node.content == Content::Table || matches!(node.style.display, taffy::Display::Flex | taffy::Display::Grid) {
            return node.baselines.first;
        }
        if self.scrolls_block(atom) { None } else { self.last_baseline(atom) }
    }

    /// Whether a box is a block container that hides or scrolls its overflow: its last baseline is its bottom margin edge,
    /// whatever is in it. (One in another direction has no baseline. The `overflow` of a button or a text field changes nothing,
    /// as in Chromium.)
    fn scrolls_block(&self, id: NodeId) -> bool {
        let node = self.node(id);
        !node.orthogonal
            && node.style.overflow.y.is_scroll_container()
            && node.style.display == taffy::Display::Block
            && matches!(node.content, Content::Blocks | Content::Inline)
            && self.labelled_controls.get(node.entity).is_none()
    }

    /// The last baseline of a box in an `inline-block` (or of the `inline-block` itself) that has been laid out, from the top of
    /// its border box. <https://drafts.csswg.org/css-align-3/#baseline-export>
    pub(super) fn last_baseline(&self, id: NodeId) -> Option<f32> {
        let node = self.node(id);
        match node.content {
            // (the lines are not in the direction that the box is aligned in)
            _ if node.orthogonal => None,
            // (the tables in an `inline-block` are skipped)
            Content::Table => None,
            Content::Blocks if node.columns.is_none() && node.style.display == taffy::Display::Block => self.last_baseline_in(id),
            _ => node.baselines.last.or(node.baselines.first),
        }
    }

    /// The last baseline of the blocks that are in a block container.
    pub(super) fn last_baseline_in(&self, id: NodeId) -> Option<f32> {
        self.window_children(id).rev().find_map(|child| {
            let node = self.node(child);
            let style = &node.style;
            if style.display == taffy::Display::None || style.float.is_floated() || node_is_out_of_flow(self, child) {
                return None;
            }
            let layout = &node.layout;
            let baseline =
                if self.scrolls_block(child) { layout.size.height + layout.margin.bottom } else { self.last_baseline(child)? };
            Some(layout.location.y - self.relative_offset(id, child) + baseline)
        })
    }

    /// How far down `position: relative` has moved a box in a block container: the baselines are the ones of the box where it
    /// was.
    fn relative_offset(&self, id: NodeId, child: NodeId) -> f32 {
        let style = &self.node(child).style;
        if style.position != taffy::Position::Relative {
            return 0.0;
        }
        let container = self.node(id);
        let height = (!container.style.size.height.is_auto()).then(|| container.layout.content_box_height());
        let offset = |inset: taffy::LengthPercentageAuto| inset.maybe_resolve(height, calc);
        offset(style.inset.top).or_else(|| offset(style.inset.bottom).map(|bottom| -bottom)).unwrap_or(0.0)
    }

    /// Lays out a box with inline content: its content size is the size of its lines.
    pub(super) fn compute_inline_layout(&mut self, id: NodeId, inputs: LayoutInput) -> LayoutOutput {
        let node = self.node(id);
        if node.atoms_done && !node.atoms.is_empty() && (is_width_probe(&inputs) || self.atom_probes > 0) {
            return self.probe_again(id, inputs);
        }
        self.ensure_atoms(id, &inputs);
        let variant = self.variant_of(id);
        // the lines beside floats are narrower (see `refine_float_shapes`)
        let shape = self.node(id).float_shape.clone();
        let entity = self.node(id).entity;
        if let Some(ifc) = self.inline_ctxs.get_mut(entity) {
            if ifc.shape != shape {
                ifc.shape = shape.clone();
            }
        }

        let node = &self.nodes[id];
        let entity = node.entity;
        let ifc = self.inline_ctxs.get(entity).map(|ifc| ifc.view(self.break_points));
        let text_runs = self.text_runs;
        let intrinsic_sizes = &*self.intrinsic_sizes;
        let aligns = self.aligns;
        let line_cache = &mut self.lines;
        let text_indent = self.computed_values.get(entity).map(|s| s.text.text_indent.amount);
        let run_mode = inputs.run_mode;
        // the lines that the page has of the paragraph, if it is cut (see `super::window`)
        let cut = self.fragmentainer.as_ref().and_then(|within| within.window.cut_of(id));
        let style = node.window_style.as_ref().unwrap_or(&node.style);
        // Taffy gives the measure function a known size of the border box (`known`) but the
        // available space of the content box, so the lines must not be broken for `known`
        // itself: a cell that a grid track makes 16px wider than its content would otherwise
        // be measured with fewer lines than it gets when it is laid out for real.
        let horizontal_extras = {
            let parent_width = inputs.parent_size.width;
            (style.padding.resolve_or_zero(parent_width, calc)
                + style.border.resolve_or_zero(parent_width, calc))
            .horizontal_axis_sum()
        };

        // (first baseline, last baseline) relative to the top of the content box
        let mut baselines = None;
        // the width and the indent that the lines were broken for
        let mut measured = None;
        let mut content_sized = false;
        let mut broken_lines = None;
        let mut blank_below = 0.0;
        let mut output = compute_leaf_layout(inputs, style, calc, |known, available| {
            let Some(ifc) = ifc else {
                return Size::ZERO;
            };
            let known = Size {
                width: known.width.map(|width| (width - horizontal_extras).max(0.0)),
                height: known.height,
            };
            // Percentages of `text-indent` refer to the width of the box, which is not known
            // when the box is sized by its contents.
            let definite_width = known.width.or(available.width.into_option());
            let indent = match (text_indent, definite_width) {
                (Some(indent), Some(width)) => indent.absolute(PixelLength(width)),
                (Some(indent), None) => indent.without_percentages(),
                (None, _) => PixelLength(0.0),
            };
            let (min, max) = ifc.intrinsic_widths(indent);
            // (a box that Taffy made as wide as its longest line, which is the `max` measured
            // before, may be short of it by the rounding of the sums on the way: that must not
            // break the line)
            let snap = |width: f32| if width < max.to_px() && width + MAX_CONTENT_SLACK >= max.to_px() { max.to_px() } else { width };
            // The width the lines are broken for. When Taffy lays out the box for real, the
            // definite available space is the width of its content box.
            // (the lines of a box that is sized by its content depend on its content)
            if known.width.is_none() && !(matches!(available.width, AvailableSpace::Definite(_)) && run_mode == RunMode::PerformLayout) {
                content_sized = true;
            }
            let line_width = known.width.map(snap).unwrap_or(match available.width {
                AvailableSpace::Definite(width) if run_mode == RunMode::PerformLayout => snap(width),
                AvailableSpace::Definite(width) => shrink_to_fit(min, max, PixelLength(snap(width))).to_px(),
                AvailableSpace::MinContent => min.to_px(),
                AvailableSpace::MaxContent => max.to_px(),
            });
            // The width of the content: a box that is sized by its contents is not wider than
            // its longest line
            let width = known.width.unwrap_or(match available.width {
                AvailableSpace::Definite(width) => shrink_to_fit(min, max, PixelLength(width)).to_px(),
                _ => line_width,
            });
            if run_mode == RunMode::PerformLayout {
                measured = Some((line_width, indent.to_px()));
            }
            let lines = lines_between(
                line_cache,
                ifc,
                entity.id(),
                cut,
                variant,
                PixelLength(line_width),
                indent,
                text_runs,
                intrinsic_sizes,
                aligns,
            );
            let height = lines.iter().fold(PixelLength::ZERO, |sum, line| sum + line.height);
            if let (Some(first), Some(last)) = (lines.first(), lines.last()) {
                baselines = Some((first.baseline.to_px(), (height - last.height + last.baseline).to_px()));
            }
            if run_mode == RunMode::PerformLayout {
                blank_below = lines.last().map_or(0.0, |line| ifc.blank_below(line, text_runs, intrinsic_sizes, aligns).to_px());
                broken_lines = Some(lines);
            }
            Size {
                width,
                height: known.height.unwrap_or(height.to_px()),
            }
        });

        let parent_width = inputs.parent_size.width;
        let border = style.border.resolve_or_zero(parent_width, calc);
        let padding = style.padding.resolve_or_zero(parent_width, calc);
        if let Some((first, last)) = baselines {
            let top = border.top + padding.top;
            output.baselines = Baselines {
                first: Some(top + first),
                last: Some(top + last),
            };
        }

        if inputs.run_mode == RunMode::PerformLayout {
            self.node_mut(id).blank_below = blank_below;
        }
        let has_children = self.window_children(id).next().is_some();
        let atom_oof: Vec<OofCandidate> =
            self.node(id).atoms.iter().flat_map(|&atom| self.node(atom).atom_oof.iter().copied()).collect();
        if inputs.run_mode == RunMode::PerformLayout && (has_children || !atom_oof.is_empty()) {
            // The out-of-flow boxes in inline content are placed at the start of the line that
            // they are on, or below it if they were block-level.
            // TODO: use the position in the line where the box was
            let content_left = border.left + padding.left;
            let content_top = border.top + padding.top;
            let static_position = Point {
                x: AxisStaticPosition::from_edge(content_left, AxisStaticEdge::Start),
                y: AxisStaticPosition::from_edge(content_top, AxisStaticEdge::Start),
            };
            let mut order = 0;
            for child in self.window_children(id) {
                let offset = broken_lines.as_deref().map_or(0.0, |lines| self.static_line_offset(id, child, lines));
                output.oof_candidates.push(OofCandidate {
                    node: child,
                    order,
                    position: self.node(child).style.position,
                    static_position: Point {
                        y: AxisStaticPosition::from_edge(content_top + offset, AxisStaticEdge::Start),
                        ..static_position
                    },
                });
                order += 1;
            }
            // (the ones of the inline-block boxes, with the place of the box in the line as
            // approximate as the one of the boxes of the line itself)
            for candidate in atom_oof {
                output.oof_candidates.push(OofCandidate { order, static_position, ..candidate });
                order += 1;
            }
            output.oof_positioning_area = Some(OofPositioningArea {
                size: Size {
                    width: output.size.width - border.horizontal_axis_sum(),
                    height: output.size.height - border.vertical_axis_sum(),
                },
                offset: Point {
                    x: border.left,
                    y: border.top,
                },
            });
        }
        if content_sized {
            if let Some(ifc) = self.inline_ctxs.get_mut(entity) {
                ifc.content_sized = true;
            }
        }
        if measured.is_some() {
            self.node_mut(id).measured = measured;
            self.node_mut(id).shape = shape;
        }
        output
    }

    /// How far below the top of the lines of the paragraph `id` the static position of the
    /// out-of-flow box `child` is: at the top of the line that has the end of the content in front
    /// of it, or at the bottom of that line if the box was block-level.
    fn static_line_offset(&self, id: NodeId, child: NodeId, lines: &[crate::layout::inline::MeasuredLine]) -> f32 {
        let child = self.node(child).entity;
        let Some(anchor) = self.static_anchors.get(child) else { return 0.0 };
        let Some(ifc) = self.inline_ctxs.get(self.node(id).entity) else { return 0.0 };
        let Some(index) = ifc.elements.iter().position(|&element| element == anchor.0) else { return 0.0 };
        let text_of = |index: usize| self.text_runs.get(ifc.elements[index]).map(|run| run.text.as_str());
        let forces_break = |index: usize| {
            self.computed_values
                .get(ifc.elements[index])
                .is_some_and(|style| style.box_.line_break == crate::style::properties::specified::LineBreak::Force)
        };
        // (an empty run is where the text in front of it ends; a `<br>` is an empty run, too)
        let index = (0..=index).rev().find(|&index| text_of(index) != Some("") || forces_break(index)).unwrap_or(index);
        let text = text_of(index).unwrap_or("");
        let break_points = ifc.view(self.break_points).break_points;
        let height_of = |count: usize| lines.iter().take(count).map(|line| line.height.to_px()).sum();
        // the number of lines that start in front of a place in the content
        let started = |before: &dyn Fn(usize, usize) -> bool| {
            let started = |line: &crate::layout::inline::MeasuredLine| {
                break_points.get(line.from_break).is_none_or(|start| before(start.element as usize, start.char_index()))
            };
            lines.iter().rposition(started).unwrap_or(0) + 1
        };
        // What is behind a forced break is at the top of the next line, whether there is one or not.
        if forces_break(index) || text.ends_with('\n') {
            return height_of(started(&|element, char_index| (element, char_index) < (index, text.len())));
        }
        // the line that has something of the anchor, or starts in front of it
        let count = started(&|element, char_index| {
            element < index
                || element == index
                    // (a line that starts inside of a formula, which has no text, has a part of it)
                    && (char_index == 0
                        || text_of(index).is_none()
                        || text.get(char_index..).is_some_and(|rest| !rest.trim().is_empty()))
        });
        let inline_level = self.computed_values.get(child).is_some_and(|style| style.box_.was_inline_level);
        height_of(if inline_level { count - 1 } else { count })
    }

    /// Corrects the static positions of the out-of-flow boxes that the layout of the box `id`
    /// reports, where Taffy does not know the place that the box has in the document. `parent_width`
    /// is the width that percentages of the padding of `id` refer to.
    pub(super) fn adjust_static_positions(&self, id: NodeId, output: &mut LayoutOutput, parent_width: Option<f32>) {
        let mirrored = self.node(id).mirror_rtl;
        let candidates = output.oof_candidates.take();
        for mut candidate in candidates.as_slice().iter().copied() {
            let node = self.node(candidate.node);
            let x = &mut candidate.static_position.x;
            if !node.pinned_from.is_empty() {
                if self.is_child(id, candidate.node) {
                    let (left, right, rtl) = self.static_inline_area(id, &node.pinned_from, output.size.width, parent_width);
                    x.area = Line { start: left, end: right };
                    if rtl {
                        x.align = flipped(x.align);
                    }
                }
            } else if mirrored && !node.mirrored_oof {
                // The layout of a right-to-left box is mirrored afterwards, and its
                // positioned boxes are not, so their static positions have to be.
                let (left, right) = self.content_edges(id, output.size.width, parent_width);
                match self.child_around(id, candidate.node) {
                    // (its position is mirrored already, and the one in front of that is what
                    // the static position was moved by)
                    Some(child) if child != candidate.node => {
                        let layout = &self.node(child).layout;
                        // (a caption is not in the content box of its table)
                        let caption = self.node(id).table.as_ref().is_some_and(|table| table.is_caption(child));
                        let (left, right) = if caption { (0.0, output.size.width) } else { (left, right) };
                        let moved = 2.0 * layout.location.x + layout.size.width - left - right;
                        x.area.start += moved;
                        x.area.end += moved;
                    }
                    _ => {
                        x.area = Line { start: left + right - x.area.end, end: left + right - x.area.start };
                        x.align = flipped(x.align);
                    }
                }
            } else if mirrored {
                // The box is mirrored in the padding box of this one (`mirror_hoisted`), but its
                // static position is one in the content box, whose paddings may not be the same.
                let padding = self.active_style(id).padding.resolve_or_zero(parent_width, calc);
                x.area.start += padding.right - padding.left;
                x.area.end += padding.right - padding.left;
            }
            output.oof_candidates.push(candidate);
        }
    }

    fn is_child(&self, parent: NodeId, child: NodeId) -> bool {
        self.flow.as_ref().is_some_and(|flow| flow.parents[self.nodes.slot(child)] == Some(parent))
    }

    /// The child of the box `id` that is, or has in it, the box `inner`. None for what is in an
    /// `inline-block` box of its lines.
    fn child_around(&self, id: NodeId, inner: NodeId) -> Option<NodeId> {
        let flow = self.flow.as_ref()?;
        let mut child = inner;
        loop {
            let parent = flow.parents[self.nodes.slot(child)]?;
            if parent == id {
                return (!self.node(id).atoms.contains(&child)).then_some(child);
            }
            child = parent;
        }
    }

    /// The left and right edges of the content box of a box whose border box is `width` wide,
    /// from its left border edge.
    fn content_edges(&self, id: NodeId, width: f32, basis: Option<f32>) -> (f32, f32) {
        let style = self.active_style(id);
        let edges = style.padding.resolve_or_zero(basis, calc) + style.border.resolve_or_zero(basis, calc);
        (edges.left, width - edges.right)
    }

    /// The left and right edges of the content box of the last one of `path`, blocks that are in
    /// each other, in the box `id` (`width` wide), and whether that one is right-to-left. The
    /// boxes may be on another page, so their widths are computed as CSS 2.1 10.3.3 has it. At a box
    /// whose children are not blocks as wide as it is (a flex container, a table), it is the
    /// content box of that one.
    fn static_inline_area(&self, id: NodeId, path: &[NodeId], width: f32, basis: Option<f32>) -> (f32, f32, bool) {
        let (mut left, mut right) = self.content_edges(id, width, basis);
        let mut parent = id;
        for &child in path {
            let node = self.node(parent);
            if node.style.display != taffy::Display::Block || node.content != Content::Blocks || node.columns.is_some() {
                break;
            }
            let style = &self.node(child).style;
            if style.float.is_floated() {
                break;
            }
            let available = right - left;
            let basis = Some(available);
            let (inner_left, inner_right) = self.content_edges(child, 0.0, basis);
            let extras = inner_left - inner_right;
            let border_box = |size: Option<f32>| {
                size.map(|size| if style.box_sizing == taffy::BoxSizing::ContentBox { size + extras } else { size.max(extras) })
            };
            let margin_left = style.margin.left.resolve_to_option(available, calc);
            let margin_right = style.margin.right.resolve_to_option(available, calc);
            let margins = margin_left.unwrap_or(0.0) + margin_right.unwrap_or(0.0);
            let mut size = border_box(style.size.width.maybe_resolve(basis, calc)).unwrap_or(available - margins);
            if let Some(max) = border_box(style.max_size.width.maybe_resolve(basis, calc)) {
                size = size.min(max);
            }
            if let Some(min) = border_box(style.min_size.width.maybe_resolve(basis, calc)) {
                size = size.max(min);
            }
            let free = (available - size - margins).max(0.0);
            // (the margins of the children of a right-to-left box are swapped for its layout, which
            // is mirrored)
            let offset = match (margin_left, margin_right) {
                (Some(margin), _) => margin,
                (None, None) => free / 2.0,
                (None, Some(_)) => free,
            };
            left = if node.mirror_rtl { right - offset - size } else { left + offset };
            right = left + size + inner_right;
            left += inner_left;
            parent = child;
        }
        let rtl = path.last().is_some_and(|&last| {
            self.computed_values
                .get(self.node(last).entity)
                .is_some_and(|style| style.text.direction == crate::style::properties::specified::Direction::Rtl)
        });
        (left, right, rtl)
    }

    fn compute_replaced_layout(&mut self, id: NodeId, inputs: LayoutInput) -> LayoutOutput {
        let node = &self.nodes[id];
        // An image is as big as the image, however often it was an inline-block atom before (which
        // stores the size of its margin box as its `IntrinsicSize`).
        let image = self.images.get(node.entity).map(|image| (image.width, image.height));
        // (a `<canvas>` is sized like an image)
        let image = image.or_else(|| {
            self.canvases.get(node.entity).map(|canvas| (canvas.width, canvas.height))
        });
        // The padding and border, which the sizes of the content box do not include. (The sizes
        // that Taffy knows are the ones of the border box.)
        let extras = {
            let style = &node.style;
            let basis = inputs.parent_size.width;
            let edges = style.padding.resolve_or_zero(basis, calc) + style.border.resolve_or_zero(basis, calc);
            (edges.horizontal_axis_sum(), edges.vertical_axis_sum())
        };
        // An image is as big as its pixels, or as the sizes that are given for it, but within
        // `min-` and `max-width` and `-height`, which then change the other side too (CSS 2.1
        // 10.4: the size keeps its proportions). Only horizontal boxes: the sizes of a vertical
        // flow are turned around.
        let border_box = node.style.box_sizing == taffy::BoxSizing::BorderBox;
        let to_content = |value: Option<f32>, extra: f32| {
            value.map(|value| if border_box { (value - extra).max(0.0) } else { value })
        };
        let ratio_only = self.images.get(node.entity).is_some_and(|image| image.ratio_only);
        let limits = image.filter(|_| !node.flow.is_vertical() && !ratio_only).map(|natural| {
            // an `aspect-ratio` that is not `auto` replaces the ratio of the image
            let natural = match node.style.aspect_ratio {
                Some(ratio) if ratio > 0.0 => (natural.0, natural.0 / ratio),
                _ => natural,
            };
            let parent = inputs.parent_size;
            let style = &node.style;
            let size = |dimension: taffy::Dimension, basis: Option<f32>| dimension.maybe_resolve(basis, calc);
            let limit = |dimension: taffy::LengthPercentageAuto, basis: Option<f32>| {
                dimension.maybe_resolve(basis, calc)
            };
            let mut specified = (
                to_content(size(style.size.width, parent.width), extras.0),
                to_content(size(style.size.height, parent.height), extras.1),
            );
            let content = self.content_of_image(id, natural, specified.0);
            let min = (
                to_content(limit(style.min_size.width, parent.width), extras.0).unwrap_or(0.0),
                content.0.or(to_content(limit(style.min_size.height, parent.height), extras.1)).unwrap_or(0.0),
            );
            let max = (
                to_content(limit(style.max_size.width, parent.width), extras.0).unwrap_or(f32::INFINITY),
                content.1.or(to_content(limit(style.max_size.height, parent.height), extras.1)).unwrap_or(f32::INFINITY),
            );
            // an `aspect-ratio` without `auto` is the ratio of the border box in a `border-box`
            if let (true, Some(ratio), false) = (border_box, node.style.aspect_ratio, natural_ratio_of(self, node.entity)) {
                if ratio > 0.0 {
                    match specified {
                        (Some(w), None) => specified.1 = Some(((w + extras.0) / ratio - extras.1).max(0.0)),
                        (None, Some(h)) => specified.0 = Some(((h + extras.1) * ratio - extras.0).max(0.0)),
                        _ => {}
                    }
                }
            }
            if self.canvases.get(node.entity).is_some_and(|canvas| canvas.ratioless) {
                specified = (specified.0.or(Some(natural.0)), specified.1.or(Some(natural.1)));
            }
            (natural, specified, min, max)
        });
        // the size of the box, if it has no size from its container yet
        let given = limits.map(|(natural, specified, min, max)| {
            replaced::constrain(natural, specified, min, max)
        });
        let image = match (limits, given) {
            (Some((natural, _, min, max)), _) => {
                Some(replaced::constrain(natural, (None, None), min, max))
            }
            _ => image,
        };
        // the size of an image is physical: in a vertical flow the width is the block size
        let ratioless = self.canvases.get(node.entity).is_some_and(|canvas| canvas.ratioless);
        // a box without a ratio is the size that its sides give, as a whole
        let image = if ratioless { given.or(image) } else { image };
        let image = image.map(|size| node.flow.swap(size));
        let intrinsic = if image.is_some() {
            None
        } else {
            self.intrinsic_sizes.get(node.entity).copied()
        };
        // The box has the size that its sides and limits give if its container gives it none.
        let own_style = given
            .filter(|_| inputs.known_dimensions.width.is_none() && inputs.known_dimensions.height.is_none())
            .map(|(width, height)| {
                let mut style = node.style.clone();
                let border_box_size = |content: f32, extra: f32| if border_box { content + extra } else { content };
                style.size.width = taffy::Dimension::length(border_box_size(width, extras.0));
                style.size.height = taffy::Dimension::length(border_box_size(height, extras.1));
                // (the limits are in the size now)
                style.min_size = taffy::Size { width: taffy::style_helpers::auto(), height: taffy::style_helpers::auto() };
                style.max_size = taffy::Size { width: taffy::style_helpers::auto(), height: taffy::style_helpers::auto() };
                style.aspect_ratio = None;
                style
            });
        let style = own_style.as_ref().unwrap_or(&node.style);
        // An image with a size on one side only (a flex item whose main size was resolved, or a
        // stretched grid item) has the other side from its proportions.
        // (an `aspect-ratio` that is not `auto` is the ratio instead of the one of the image)
        let ratio = node
            .style
            .aspect_ratio
            .or_else(|| image.filter(|&(w, h)| !ratioless && w > 0.0 && h > 0.0).map(|(w, h)| w / h));
        // an `aspect-ratio` without `auto` is the ratio of the box that `box-sizing` gives
        let ratio_extras = if border_box && node.style.aspect_ratio.is_some() && !natural_ratio_of(self, node.entity) {
            (0.0, 0.0)
        } else {
            extras
        };
        let mut output = compute_leaf_layout(inputs, style, calc, |known, available| Size {
            width: known.width.unwrap_or_else(|| match (known.height, ratio) {
                (Some(height), Some(ratio)) => ((height - ratio_extras.1).max(0.0) * ratio + ratio_extras.0 - extras.0).max(0.0),
                // a ratio without a size takes the width that is there (none for a box that is
                // sized by its content)
                _ if ratio_only => available
                    .width
                    .into_option()
                    .or(inputs.parent_size.width)
                    .unwrap_or(0.0)
                    .max(0.0),
                _ => image.map_or_else(|| intrinsic.and_then(|s| s.width()).map_or(0.0, |w| w.to_px()), |i| i.0),
            }),
            height: known.height.unwrap_or_else(|| match (known.width, ratio) {
                (Some(width), Some(ratio)) => ((width - ratio_extras.0).max(0.0) / ratio + ratio_extras.1 - extras.1).max(0.0),
                (None, Some(ratio)) if ratio_only => {
                    available.width.into_option().or(inputs.parent_size.width).unwrap_or(0.0).max(0.0) / ratio
                }
                _ => image.map_or_else(|| intrinsic.and_then(|s| s.height()).map_or(0.0, |h| h.to_px()), |i| i.1),
            }),
        });
        if let Some(IntrinsicSize::SizeWithBaseline { baseline, .. }) = intrinsic {
            output.baselines = Baselines::from_first(Some(baseline.to_px()));
        }
        output
    }
}

/// Whether the `aspect-ratio` of a box has `auto` (or is not given): the natural ratio of an
/// image then is the one of its content box.
fn natural_ratio_of(tree: &UmbruchTree<'_, '_>, entity: Entity) -> bool {
    tree.computed_values.get(entity).is_none_or(|style| style.box_.aspect_ratio.auto)
}

/// A place where a line of a paragraph ends, in the cut of the paragraph that the kernel stores:
/// the break and how the line that ends there fits. The breaking of the rest of the paragraph
/// depends on both, so cuts at the same break that follow lines that fit differently are not the
/// same place.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub(super) struct LineCut {
    pub at: usize,
    pub fitness: u8,
}

impl LineCut {
    pub fn of(cut: umbruch_paginate::Cut) -> LineCut {
        LineCut {
            at: (cut.0 >> 2) as usize,
            fitness: (cut.0 & 3) as u8,
        }
    }

    /// The cut, which is ordered by the break first, so that the cuts of a paragraph are in the
    /// order of the paragraph.
    pub fn cut(self) -> umbruch_paginate::Cut {
        umbruch_paginate::Cut(((self.at as u32) << 2) | u32::from(self.fitness & 3))
    }
}

/// The lines of paragraphs, by the paragraph, the place where they start, and the width.
pub(super) type LineCache = HashMap<(u32, Option<LineCut>, u64), SharedLines>;

/// The lines of a paragraph from one of them to the end: a range of lines that are shared. The
/// lines of a paragraph after a line of the whole paragraph are a part of the lines of the whole
/// paragraph (see [`lines_from`]), so they are not copied: a paragraph of `n` lines would
/// otherwise keep `n²/2` lines in the cache. The ways to break a paragraph share their lines too
/// (see [`variants_from`]).
#[derive(Debug, Clone)]
pub(super) struct SharedLines {
    lines: Rc<[crate::layout::inline::MeasuredLine]>,
    start: usize,
    end: usize,
}

impl SharedLines {
    fn new(lines: &[crate::layout::inline::MeasuredLine]) -> Self {
        SharedLines { lines: Rc::from(lines), start: 0, end: lines.len() }
    }

    /// The lines from the line `start` of these on.
    fn after(&self, start: usize) -> Self {
        SharedLines { lines: self.lines.clone(), start: self.start + start, end: self.end }
    }
}

impl std::ops::Deref for SharedLines {
    type Target = [crate::layout::inline::MeasuredLine];

    fn deref(&self) -> &Self::Target {
        &self.lines[self.start..self.end]
    }
}

thread_local! {
    /// The lines that the paragraphs are broken into, and where the ways to break them end in
    /// them, before the lines are kept (as [`SharedLines`]): one buffer serves every paragraph.
    static MEASURED: std::cell::RefCell<(Vec<crate::layout::inline::MeasuredLine>, Vec<usize>)> = Default::default();
}

/// The lines that `compute` breaks the paragraph `node` into, kept. A paragraph that cannot be
/// broken has no lines.
fn measured_lines(
    node: u32,
    compute: impl FnOnce(&mut Vec<crate::layout::inline::MeasuredLine>) -> Result<(), String>,
) -> SharedLines {
    MEASURED.with_borrow_mut(|(lines, _)| {
        if let Err(error) = compute(lines) {
            log::error!("cannot break lines of {:?}: {}", node, error);
            lines.clear();
        }
        SharedLines::new(lines)
    })
}

/// The ways to break a paragraph from the break `from` (the start of the paragraph if there is none)
/// to its end, for a line width: the lines of [`lines_from`], and, if `extra` is not 0, the
/// breakings with the least demerits for the numbers of lines that are up to `extra` fewer and
/// more than the paragraph has when it is broken from the break, in the order of their number
/// of lines. They are broken from the start state of the cut, so the rest of a paragraph after a cut
/// has variants of its own, and not those of the whole paragraph.
#[allow(clippy::too_many_arguments)]
pub(super) fn variants_from(
    cache: &mut LineCache,
    ifc: InlineView<'_>,
    node: u32,
    from: Option<LineCut>,
    line_width: PixelLength,
    indent: PixelLength,
    extra: u32,
    text_runs: &ReadStorage<TextRun>,
    intrinsic_sizes: &WriteStorage<IntrinsicSize>,
    aligns: &ReadStorage<crate::layout::components::VerticalAlignment>,
) -> Vec<SharedLines> {
    let first = lines_from(cache, ifc, node, from, line_width, indent, text_runs, intrinsic_sizes, aligns);
    if extra == 0 {
        return vec![first];
    }
    let (start, fitness) = match from {
        Some(from) => (from.at, from.fitness),
        None => (0, umbruch_paginate::paragraph::LineStart::DECENT),
    };
    let mut others = MEASURED.with_borrow_mut(|(lines, ends)| {
        lines.clear();
        ends.clear();
        if let Err(error) = ifc.compute_variants_into(
            start, fitness, None, extra, line_width, indent, text_runs, intrinsic_sizes, aligns, lines, Some(ends),
        ) {
            log::error!("cannot break lines of {:?}: {}", node, error);
            return vec![];
        }
        // (the breakings share one slice of lines)
        let shared: Rc<[crate::layout::inline::MeasuredLine]> = Rc::from(&lines[..]);
        let mut others = Vec::with_capacity(ends.len());
        let mut start = 0;
        for &end in ends.iter() {
            // (a breaking of the number of lines of the first is the first, or one of equal
            // demerits)
            if end > start && end - start != first.len() {
                others.push(SharedLines { lines: shared.clone(), start, end });
            }
            start = end;
        }
        others
    });
    others.sort_by_key(|lines| lines.len());
    let mut variants = vec![first];
    variants.extend(others);
    variants
}

/// The lines of a paragraph that are on a page: all of them if the page has the whole paragraph,
/// and else the lines from the cut where the page starts in the paragraph to the cut where it
/// ends (`cut`: where the paragraph is cut by the page).
#[allow(clippy::too_many_arguments)]
pub(super) fn lines_between(
    cache: &mut LineCache,
    ifc: InlineView<'_>,
    node: u32,
    cut: Option<(Option<umbruch_paginate::Cut>, Option<umbruch_paginate::Cut>)>,
    variant: (usize, u32),
    line_width: PixelLength,
    indent: PixelLength,
    text_runs: &ReadStorage<TextRun>,
    intrinsic_sizes: &WriteStorage<IntrinsicSize>,
    aligns: &ReadStorage<crate::layout::components::VerticalAlignment>,
) -> Vec<crate::layout::inline::MeasuredLine> {
    // the lines to the end of the paragraph, from the cut where the page starts in it: in the way
    // that the page chose, which is a number in the list of the ways to break it
    let from_start = |cache: &mut LineCache, from: Option<LineCut>| {
        let (way, extra) = variant;
        if way > 0 {
            if let Some(lines) =
                variants_from(cache, ifc, node, from, line_width, indent, extra, text_runs, intrinsic_sizes, aligns).get(way)
            {
                return lines.clone();
            }
        }
        lines_from(cache, ifc, node, from, line_width, indent, text_runs, intrinsic_sizes, aligns)
    };
    let Some((from, to)) = cut else {
        return from_start(cache, None).to_vec();
    };
    let from = from.map(LineCut::of);
    let lines = from_start(cache, from);
    match to {
        None => lines.to_vec(),
        Some(to) => lines_until(&lines, ifc, from, LineCut::of(to), line_width, indent, text_runs, intrinsic_sizes, aligns),
    }
}

/// The lines of a part of a paragraph that ends at the break `to`, which is any place where
/// the paragraph can be broken, from the break `from` (the start of the paragraph if there is
/// none). `lines` are the lines from `from` to the end of the paragraph. A line of them that ends at
/// `to` ends the part, and the lines before it are the part. If there is none, the part is broken
/// for itself: its last line ends at `to` and is a line like the others.
#[allow(clippy::too_many_arguments)]
pub(super) fn lines_until(
    lines: &[crate::layout::inline::MeasuredLine],
    ifc: InlineView<'_>,
    from: Option<LineCut>,
    to: LineCut,
    line_width: PixelLength,
    indent: PixelLength,
    text_runs: &ReadStorage<TextRun>,
    intrinsic_sizes: &WriteStorage<IntrinsicSize>,
    aligns: &ReadStorage<crate::layout::components::VerticalAlignment>,
) -> Vec<crate::layout::inline::MeasuredLine> {
    if let Some(index) = lines.iter().position(|line| line.to_break == to.at) {
        return lines[..=index].to_vec();
    }
    let (start, fitness) = match from {
        Some(from) => (from.at, from.fitness),
        None => (0, umbruch_paginate::paragraph::LineStart::DECENT),
    };
    ifc.compute_lines_from(start, fitness, Some(to.at), line_width, indent, text_runs, intrinsic_sizes, aligns)
        .unwrap_or_else(|error| {
            log::error!("cannot break lines of a part of a paragraph: {}", error);
            vec![]
        })
}

/// The lines of a paragraph from the break `from` (the start of the paragraph if there is none)
/// to its end, for a line width. The lines of the paragraph that follow a break that ends a line of
/// the paragraph in the same width are the lines that the whole paragraph has: they do not
/// depend on how the paragraph got to the break. Otherwise the rest of the paragraph is broken
/// for the width of the page.
#[allow(clippy::too_many_arguments)]
pub(super) fn lines_from(
    cache: &mut LineCache,
    ifc: InlineView<'_>,
    node: u32,
    from: Option<LineCut>,
    line_width: PixelLength,
    indent: PixelLength,
    text_runs: &ReadStorage<TextRun>,
    intrinsic_sizes: &WriteStorage<IntrinsicSize>,
    aligns: &ReadStorage<crate::layout::components::VerticalAlignment>,
) -> SharedLines {
    // (the lines of a paragraph that goes around floats are not those of one that does not)
    let shape_key = {
        use std::hash::{Hash, Hasher};
        let mut hasher = rustc_hash::FxHasher::default();
        for shape in &ifc.shape {
            shape.offset.hash(&mut hasher);
            shape.reduction.hash(&mut hasher);
        }
        hasher.finish() as u32
    };
    // (the width in 1/1024 px: the page and Taffy add up the width of the same box in other
    // orders, and get widths that are a rounding apart, which break the lines the same)
    let width_key = (line_width.to_px() * 1024.0).round() as i32 as u32;
    let key = (node, from, u64::from(width_key) | (u64::from(shape_key) << 32));
    if let Some(lines) = cache.get(&key) {
        return lines.clone();
    }
    let lines = match from {
        None => measured_lines(node, |lines| {
            ifc.compute_lines_into(
                0, umbruch_paginate::paragraph::LineStart::DECENT, None, line_width, indent, text_runs, intrinsic_sizes, aligns, lines,
            )
        }),
        Some(from) => {
            let whole = lines_from(cache, ifc, node, None, line_width, indent, text_runs, intrinsic_sizes, aligns);
            // (the lines after a line of the whole paragraph that ends there and fits the same way
            // are those of the whole paragraph; after one that fits another way, the rest is
            // broken for the line in front)
            match whole.iter().position(|line| line.to_break == from.at && line.fitness == from.fitness) {
                Some(index) => {
                    let lines = whole.after(index + 1);
                    cache.insert(key, lines.clone());
                    return lines;
                }
                None => measured_lines(node, |lines| {
                    ifc.compute_lines_into(
                        from.at, from.fitness, None, line_width, indent, text_runs, intrinsic_sizes, aligns, lines,
                    )
                }),
            }
        }
    };
    cache.insert(key, lines.clone());
    lines
}

/// The input of the layout of an orthogonal flow, seen from the flow itself: the axes turned
/// around.
pub(super) fn transpose_input(inputs: LayoutInput) -> LayoutInput {
    fn swap<T>(size: Size<T>) -> Size<T> {
        Size { width: size.height, height: size.width }
    }
    LayoutInput {
        run_mode: inputs.run_mode,
        sizing_mode: inputs.sizing_mode,
        axis: match inputs.axis {
            RequestedAxis::Horizontal => RequestedAxis::Vertical,
            RequestedAxis::Vertical => RequestedAxis::Horizontal,
            RequestedAxis::Both => RequestedAxis::Both,
        },
        known_dimensions: swap(inputs.known_dimensions),
        known_dimensions_are_definite: swap(inputs.known_dimensions_are_definite),
        parent_size: swap(inputs.parent_size),
        available_space: swap(inputs.available_space),
        // an orthogonal flow is a formatting context of its own: nothing collapses through it
        vertical_margins_are_collapsible: Line::FALSE,
    }
}

/// The result of the layout of an orthogonal flow, seen from its parent.
fn transpose_output(output: &mut LayoutOutput) {
    output.size = Size { width: output.size.height, height: output.size.width };
    // the baselines and the margins are in the axes of the flow
    output.baselines = Baselines::NONE;
    output.top_margin = taffy::CollapsibleMarginSet::ZERO;
    output.bottom_margin = taffy::CollapsibleMarginSet::ZERO;
    output.margins_can_collapse_through = false;
}

// --- Taffy traits ---

#[derive(Clone, Copy)]
pub(super) enum SiblingLinks<'a, 'w> {
    Css(&'a Hierarchy<'w>),
    Taffy(&'a WriteHierarchy<'w, TaffyHierarchy>),
}

impl SiblingLinks<'_, '_> {
    fn next(self, child: Entity) -> Option<Entity> {
        match self {
            Self::Css(tree) => tree.child(child)?.next_sibling(),
            Self::Taffy(tree) => tree.child(child)?.next_sibling(),
        }
    }

    fn previous(self, child: Entity) -> Option<Entity> {
        match self {
            Self::Css(tree) => tree.child(child)?.previous_sibling(),
            Self::Taffy(tree) => tree.child(child)?.previous_sibling(),
        }
    }
}

pub(super) enum ChildIter<'a, 'w> {
    Slice(std::slice::Iter<'a, NodeId>),
    Ecs { links: SiblingLinks<'a, 'w>, front: Option<Entity>, back: Option<Entity> },
}

impl ChildIter<'_, '_> {
    pub(super) fn empty() -> Self {
        Self::Slice([].iter())
    }

    /// Keeps the range between the leading and trailing children outside the page.
    pub(super) fn trim(mut self, before: impl Fn(NodeId) -> bool, after: impl Fn(NodeId) -> bool) -> Self {
        match &mut self {
            Self::Slice(iter) => {
                let nodes = iter.as_slice();
                let start = nodes.partition_point(|&id| before(id));
                let end = nodes.partition_point(|&id| !after(id)).max(start);
                *iter = nodes[start..end].iter();
            }
            Self::Ecs { .. } => {
                while matches!(&self, Self::Ecs { front: Some(first), .. } if before(node_id(*first))) {
                    self.next();
                }
                while matches!(&self, Self::Ecs { back: Some(last), .. } if after(node_id(*last))) {
                    self.next_back();
                }
            }
        }
        self
    }
}

impl Iterator for ChildIter<'_, '_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        match self {
            Self::Slice(iter) => iter.next().copied(),
            Self::Ecs { links, front, back } => {
                let child = (*front)?;
                if *front == *back {
                    *front = None;
                    *back = None;
                } else {
                    *front = links.next(child);
                }
                Some(node_id(child))
            }
        }
    }
}

impl DoubleEndedIterator for ChildIter<'_, '_> {
    fn next_back(&mut self) -> Option<NodeId> {
        match self {
            Self::Slice(iter) => iter.next_back().copied(),
            Self::Ecs { links, front, back } => {
                let child = (*back)?;
                if *front == *back {
                    *front = None;
                    *back = None;
                } else {
                    *back = links.previous(child);
                }
                Some(node_id(child))
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct ChildCursor {
    range: Option<super::window::ShownRange>,
    index: usize,
    entity: Entity,
    last: Entity,
}

impl<'w> TraversePartialTree for UmbruchTree<'_, 'w> {
    type ChildIter<'t> = ChildIter<'t, 'w> where Self: 't;

    fn child_ids(&self, parent: NodeId) -> Self::ChildIter<'_> {
        // (the captions of a table are not in the grid of its cells: they are laid out on their own)
        let Some(table) = &self.node(parent).table else { return self.window_children(parent) };
        if let Some(captions) = table.shown_captions() {
            return ChildIter::Slice(captions.iter());
        }
        let mut children = self.window_children(parent);
        for _ in 0..table.hidden_captions() {
            children.next();
        }
        children
    }

    fn child_count(&self, parent: NodeId) -> usize {
        if self.node(parent).table.is_some() {
            return self.child_ids(parent).count();
        }
        match self.window_children(parent) {
            ChildIter::Slice(children) => children.len(),
            _ if self.child_window_range(parent).is_none() => self.nodes.child_count(parent),
            children => children.count(),
        }
    }

    fn get_child_id(&self, parent: NodeId, index: usize) -> NodeId {
        let node = self.node(parent);
        let index = match &node.table {
            Some(table) => match table.shown_captions() {
                Some(captions) => return captions[index],
                None => index + table.hidden_captions(),
            },
            None => index,
        };
        if !self.shows_children(parent) {
            return self.window_children(parent).nth(index).expect("child index out of bounds");
        }

        // Taffy requests children by index in some inner loops. Advance through the sibling
        // links across consecutive requests without scanning from the start for every child.
        let range = self.child_window_range(parent);
        let mut cursor = match node.child_cursor.get() {
            Some(cursor) if cursor.range == range && cursor.index <= index => cursor,
            _ => match self.window_children(parent) {
                ChildIter::Slice(mut children) => return *children.nth(index).expect("child index out of bounds"),
                ChildIter::Ecs { front: Some(entity), back: Some(last), .. } => ChildCursor { range, index: 0, entity, last },
                ChildIter::Ecs { .. } => panic!("child index out of bounds"),
            },
        };
        let links = self.nodes.sibling_links(parent);
        while cursor.index < index {
            assert_ne!(cursor.entity, cursor.last, "child index out of bounds");
            cursor.entity = links.next(cursor.entity)
                .expect("child index out of bounds");
            cursor.index += 1;
        }
        node.child_cursor.set(Some(cursor));
        node_id(cursor.entity)
    }
}

impl TraverseTree for UmbruchTree<'_, '_> {}

impl LayoutPartialTree for UmbruchTree<'_, '_> {
    type CoreContainerStyle<'t>
        = &'t taffy::Style
    where
        Self: 't;
    type CustomIdent = String;

    fn get_core_container_style(&self, id: NodeId) -> Self::CoreContainerStyle<'_> {
        self.active_style(id)
    }

    fn resolve_calc_value(&self, val: taffy::CalcHandle, basis: f32) -> f32 {
        calc(val, basis)
    }

    fn set_unrounded_layout(&mut self, id: NodeId, layout: &Layout) {
        let node = self.node_mut(id);
        let (padding, border) = (node.layout.padding, node.layout.border);
        node.layout = *layout;
        if node.window_item.is_some() {
            (node.layout.padding, node.layout.border) = (padding, border);
        }
    }

    fn compute_child_layout(&mut self, id: NodeId, inputs: LayoutInput) -> LayoutOutput {
        self.compute_node_layout(id, inputs, None)
    }
}

impl UmbruchTree<'_, '_> {
    fn compute_node_layout(
        &mut self,
        id: NodeId,
        mut inputs: LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> LayoutOutput {
        if self.node(id).style.display == taffy::Display::None {
            // (a float that is taken out is laid out on its own: see `beside`)
            if self.hidden.iter().any(|&(hidden, _)| hidden == id) {
                return LayoutOutput::HIDDEN;
            }
            return compute_hidden_layout(self, id);
        }
        if self.node(id).table_cell_height_is_indefinite {
            inputs.known_dimensions_are_definite.height = false;
        }
        if self.node(id).scrolls_in_cell && inputs.parent_size.height.is_none() && inputs.known_dimensions.height.is_none() {
            let (style, width) = (self.active_style(id), inputs.parent_size.width);
            let edges = style.padding.resolve_or_zero(width, calc) + style.border.resolve_or_zero(width, calc);
            inputs.known_dimensions.height = Some(edges.vertical_axis_sum());
        }
        let heights = if self.node(id).limits.is_some() { self.limit_height(id, &mut inputs) } else { None };
        // A box that is laid out as a whole for a page that has a part of it is as high as this part to its container, and not
        // to itself. A flex or grid container asks for the heights of what is in it first, and lays the items out with the
        // answer: that is one layout, which the cache has for the next page.
        let run_mode = inputs.run_mode;
        let has_width = inputs.known_dimensions.width.is_some() || matches!(inputs.available_space.width, AvailableSpace::Definite(_));
        if self.node(id).windowed == Windowed::Cut && has_width {
            // (a box with its axes turned is never split: the height that the container has for it is the one of all of it)
            if self.node(id).is_item && !self.node(id).orthogonal {
                // (what the container has given it a height for is the box as a whole, too)
                inputs.known_dimensions.height = self.fragmentainer.as_ref().and_then(|within| within.lines(id)?.whole);
                inputs.available_space.height = AvailableSpace::MaxContent;
            }
            if run_mode == RunMode::ComputeSize {
                inputs.run_mode = RunMode::PerformLayout;
                self.laid_out = true;
            }
        }
        let lay_out = |tree: &mut Self| {
            if inputs.run_mode == RunMode::ComputeSize {
                tree.measure_node(id, inputs, block_ctx)
            } else {
                tree.layout_node(id, inputs, run_mode, block_ctx)
            }
        };
        let fits = self.node(id).holds_fits && !self.node(id).orthogonal && inputs.known_dimensions.width.is_none();
        self.with_limits(id, heights, |tree| if fits { tree.with_fits(id, &inputs, lay_out) } else { lay_out(tree) })
    }

    /// Finds out the size of a box, without a layout of it unless there are floats in it: the lines beside them are only
    /// known from one.
    fn measure_node(&mut self, id: NodeId, inputs: LayoutInput, block_ctx: Option<&mut BlockContext<'_>>) -> LayoutOutput {
        let known = inputs.known_dimensions;
        let has_width = known.width.is_some() || matches!(inputs.available_space.width, AvailableSpace::Definite(_));
        let node = self.node(id);
        let asks_for_lines = self.side_floats
            && node.own_floats
            && block_ctx.is_none()
            && node.content == Content::Blocks
            && node.style.display == taffy::Display::Block
            && node.columns.is_none()
            && !node.orthogonal;
        // (the limits of the items of a container are only known from a layout, too)
        let asks_for_layout = (asks_for_lines || node.holds_limits)
            && has_width
            && known.height.is_none()
            && inputs.axis != RequestedAxis::Horizontal;
        if asks_for_layout {
            if let Some(output) = self.cache_get(id, &inputs) {
                return output;
            }
            let whole = LayoutInput { run_mode: RunMode::PerformLayout, axis: RequestedAxis::Both, ..inputs };
            let size = self.layout_node(id, whole, RunMode::PerformLayout, None).size;
            self.laid_out = true;
            let output = LayoutOutput::from_outer_size(size);
            self.cache_store(id, &inputs, output.clone());
            return output;
        }
        let around = std::mem::replace(&mut self.laid_out, false);
        let output = self.layout_node(id, inputs, RunMode::ComputeSize, block_ctx);
        if self.laid_out {
            // (what is in the box is not where the layout that the cache has of it says)
            self.node_mut(id).laid_out_in = None;
        }
        self.laid_out |= around;
        output
    }

    /// Lays out or measures a box. (`run_mode` is what it was asked for, and `inputs` has what is done.)
    fn layout_node(
        &mut self,
        id: NodeId,
        inputs: LayoutInput,
        run_mode: RunMode,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> LayoutOutput {
        // The floats in a box that is cut are not where the layout of the box as a whole has them. Nothing around the box is
        // beside them (see `flow::has_open_floats`), so they have a context that no one else sees. The box starts none, as its
        // margins still collapse with the ones in it.
        let node = self.node(id);
        if block_ctx.is_some() && node.windowed == Windowed::Cut && node.is_own_lane() && node.own_floats {
            let width = inputs.known_dimensions.width.or(inputs.available_space.width.into_option());
            let mut context = taffy::BlockFormattingContext::new();
            let mut root = context.root_block_context();
            root.set_width(width.unwrap_or(0.0));
            let mut own = root.sub_context(0.0, taffy::FloatInsets::ZERO);
            return self.layout_in_context(id, inputs, run_mode, Some(&mut own));
        }
        self.layout_in_context(id, inputs, run_mode, block_ctx)
    }

    fn layout_in_context(
        &mut self,
        id: NodeId,
        inputs: LayoutInput,
        run_mode: RunMode,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> LayoutOutput {
        // (a box that is taken from the cache does not put the floats in it into the context around it)
        if block_ctx.is_some() && self.node(id).holds_floats {
            self.node_mut(id).forget();
        }
        let mut output = compute_cached_layout(self, id, inputs, |tree, id, inputs| {
            // A container with columns is a leaf, as wide as a block and as high as its columns
            // (the one that is laid out as a plain block is the question about its content).
            if tree.node(id).columns.is_some() && tree.plain_root != Some(id) {
                tree.laid_out = true;
                return tree.compute_columns_layout(id, inputs);
            }
            // An orthogonal flow is laid out in its own axes: its parent's available space is
            // turned around, and so is the result.
            let orthogonal = tree.node(id).orthogonal;
            let inputs = if orthogonal { transpose_input(inputs) } else { inputs };
            let mut output = match tree.node(id).content {
                Content::Blocks => {
                    let output = match tree.node(id).style.display {
                        taffy::Display::Flex | taffy::Display::Grid => {
                            if tree.node(id).style.display == taffy::Display::Flex {
                                tree.set_table_bases(id, inputs);
                                tree.lay_out_items(id, inputs, |tree| compute_flexbox_layout(tree, id, inputs))
                            } else {
                                tree.lay_out_items(id, inputs, |tree| compute_grid_layout(tree, id, inputs))
                            }
                        }
                        taffy::Display::Block if !orthogonal => {
                            let bfc_root = block_ctx.is_none();
                            if bfc_root && !tree.cleared.is_empty() {
                                tree.forget_cleared(id);
                            }
                            let mut output = compute_block_layout(tree, id, inputs, block_ctx);
                            // the lines beside floats depend on where Taffy has placed them,
                            // and the placement on the lines: lay out again until they agree
                            if bfc_root && tree.side_floats && inputs.run_mode == RunMode::PerformLayout {
                                for pass in 0..MAX_FLOAT_PASSES {
                                    if !tree.refine_float_shapes(id, pass == 0) {
                                        break;
                                    }
                                    output = compute_block_layout(tree, id, inputs, None);
                                }
                            }
                            output
                        }
                        _ => compute_block_layout(tree, id, inputs, None),
                    };
                    if inputs.run_mode == RunMode::PerformLayout {
                        tree.mirror_children(id, output.size.width, inputs.parent_size.width);
                    }
                    output
                }
                Content::Inline => tree.compute_inline_layout(id, inputs),
                Content::Replaced => tree.compute_replaced_layout(id, inputs),
                Content::Table => tree.compute_table_layout(id, inputs),
            };
            // lay out the out-of-flow boxes this node is the containing block of
            if inputs.run_mode == RunMode::PerformLayout {
                tree.adjust_static_positions(id, &mut output, inputs.parent_size.width);
                tree.lay_out_positioned(id, &mut output);
                tree.mirror_hoisted(id, output.size.width);
            }
            if orthogonal {
                transpose_output(&mut output);
            }
            output
        });
        if inputs.run_mode == RunMode::PerformLayout {
            self.node_mut(id).baselines = output.baselines;
            self.cut_to_window(id, &mut output, run_mode == RunMode::PerformLayout);
        }
        output
    }
}

impl LayoutContainingBlock for UmbruchTree<'_, '_> {
    type OofItemStyle<'t>
        = &'t taffy::Style
    where
        Self: 't;

    fn get_oof_item_style(&self, id: NodeId) -> Self::OofItemStyle<'_> {
        self.item_style(id)
    }

    fn get_detailed_layout_info(&self, id: NodeId) -> &taffy::DetailedLayoutInfo<String> {
        &self.node(id).detailed
    }

    fn clear_hoisted_children(&mut self, id: NodeId) {
        self.node_mut(id).hoisted.clear();
    }

    fn add_hoisted_children(&mut self, id: NodeId, hoisted: &[NodeId]) {
        self.node_mut(id).hoisted.extend_from_slice(hoisted);
    }
}

impl CacheTree for UmbruchTree<'_, '_> {
    fn cache_get(&self, id: NodeId, input: &LayoutInput) -> Option<LayoutOutput> {
        // (a container with columns lays out its columns whenever it is asked for a layout)
        let node = self.node(id);
        let changed = node.windowed == Windowed::Changed;
        if node.columns.is_some() || (input.run_mode == RunMode::PerformLayout && node.laid_out_in != Some(changed)) {
            return None;
        }
        // (what is laid out differently for a window is not what the cache has been filled with)
        let cache = if changed { node.window_cache.as_deref()? } else { &node.cache };
        cache.get(input)
    }

    fn cache_store(&mut self, id: NodeId, input: &LayoutInput, output: LayoutOutput) {
        let node = self.node_mut(id);
        if node.columns.is_some() {
            return;
        }
        let changed = node.windowed == Windowed::Changed;
        let cache = if changed { node.window_cache.get_or_insert_default() } else { &mut node.cache };
        cache.store(input, output);
        if input.run_mode == RunMode::PerformLayout {
            node.laid_out_in = Some(changed);
        }
    }

    fn cache_clear(&mut self, id: NodeId) {
        self.node_mut(id).forget();
    }
}

impl LayoutBlockContainer for UmbruchTree<'_, '_> {
    type BlockContainerStyle<'t>
        = &'t taffy::Style
    where
        Self: 't;
    type BlockItemStyle<'t>
        = &'t taffy::Style
    where
        Self: 't;

    fn get_block_container_style(&self, id: NodeId) -> Self::BlockContainerStyle<'_> {
        self.active_style(id)
    }

    fn get_block_child_style(&self, id: NodeId) -> Self::BlockItemStyle<'_> {
        self.item_style(id)
    }

    fn compute_block_child_layout(
        &mut self,
        id: NodeId,
        inputs: LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> LayoutOutput {
        // A block in the parent's formatting context can collapse margins through its children.
        self.compute_node_layout(id, inputs, block_ctx)
    }
}

impl LayoutFlexboxContainer for UmbruchTree<'_, '_> {
    type FlexboxContainerStyle<'t>
        = &'t taffy::Style
    where
        Self: 't;
    type FlexboxItemStyle<'t>
        = &'t taffy::Style
    where
        Self: 't;

    fn get_flexbox_container_style(&self, id: NodeId) -> Self::FlexboxContainerStyle<'_> {
        self.active_style(id)
    }

    fn get_flexbox_child_style(&self, id: NodeId) -> Self::FlexboxItemStyle<'_> {
        self.item_style(id)
    }
}

impl LayoutGridContainer for UmbruchTree<'_, '_> {
    type GridContainerStyle<'t>
        = &'t taffy::Style
    where
        Self: 't;
    type GridItemStyle<'t>
        = &'t taffy::Style
    where
        Self: 't;

    fn get_grid_container_style(&self, id: NodeId) -> Self::GridContainerStyle<'_> {
        self.active_style(id)
    }

    fn get_grid_child_style(&self, id: NodeId) -> Self::GridItemStyle<'_> {
        self.item_style(id)
    }

    fn set_detailed_grid_info(&mut self, id: NodeId, info: DetailedGridInfo<String>) {
        let node = self.node_mut(id);
        node.grid_tracks = Some(GridTracks {
            rows: info.rows.positions.clone(),
            columns: info.columns.positions.clone(),
        });
        node.detailed = taffy::DetailedLayoutInfo::Grid(Box::new(info));
    }
}

/// Whether a node is taken out of the flow.
/// A float beside a paragraph: the margin box of the float, as the layout of the block formatting
/// context placed it, relative to the content box of the paragraph, and whether the float is at
/// the left.
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct FloatBeside {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
    pub at_left: bool,
}

/// What floats take of the lines of a paragraph whose content box is at the origin and `width` wide,
/// in its first `most` rows at most: per row of the strut height, how far the line is moved from the left and by
/// how much it is narrower. The lines of a paragraph that is `mirrored` are moved by the floats that
/// Taffy has at the right.
pub(super) fn shape_beside(floats: &[FloatBeside], width: f32, most: f32, strut: f32, mirrored: bool) -> Vec<LineShape> {
    let mut shape = vec![];
    if floats.is_empty() {
        return shape;
    }
    let bottom = floats
        .iter()
        .filter(|float| float.right > 0.0 && float.left < width)
        .map(|float| float.bottom)
        .fold(0.0, f32::max);
    // (The shape does not depend on how many lines the paragraph has, which the paginator does not
    // know: the lines are chosen together, for the rows that they could be in. A float can be of any
    // height, but no page has as many lines.)
    const MOST_ROWS: f32 = 4096.0;
    let rows = (bottom / strut).ceil().max(0.0).min(most).min(MOST_ROWS) as usize;
    for row in 0..rows {
        let (band_top, band_bottom) = (row as f32 * strut, (row + 1) as f32 * strut);
        let (mut at_left, mut at_right) = (0.0f32, 0.0f32);
        for float in floats {
            // (a float that only touches the band, within rounding, is not beside it)
            if float.top < band_bottom - 0.01 && float.bottom > band_top + 0.01 {
                if float.at_left {
                    at_left = at_left.max(float.right.clamp(0.0, width));
                } else {
                    at_right = at_right.max((width - float.left).clamp(0.0, width));
                }
            }
        }
        shape.push(LineShape {
            offset: PixelLength::from_px(if mirrored { at_right } else { at_left }),
            reduction: PixelLength::from_px(at_left + at_right),
        });
    }
    while shape.last().is_some_and(|line| *line == LineShape::default()) {
        shape.pop();
    }
    shape
}

/// The alignment in a static position that is mirrored.
fn flipped(align: taffy::tree::AxisStaticAlign) -> taffy::tree::AxisStaticAlign {
    let flip = |edge| match edge {
        AxisStaticEdge::Start => AxisStaticEdge::End,
        AxisStaticEdge::End => AxisStaticEdge::Start,
        AxisStaticEdge::Center => AxisStaticEdge::Center,
    };
    taffy::tree::AxisStaticAlign { keyword: flip(align.keyword), fallback: flip(align.fallback), ..align }
}

pub(super) fn node_is_out_of_flow(tree: &UmbruchTree, id: NodeId) -> bool {
    tree.computed_values
        .get(tree.node(id).entity)
        .is_some_and(is_out_of_flow)
}

#[cfg(test)]
#[test]
fn node_id_distinguishes_reused_entity_indices() {
    use specs::{Builder, World, WorldExt};

    let mut world = World::new();
    let original = world.create_entity().build();
    let original_id = node_id(original);
    world.delete_entity(original).unwrap();
    let replacement = world.create_entity().build();
    let replacement_id = node_id(replacement);

    assert_eq!(original.id(), replacement.id());
    assert_ne!(original.r#gen(), replacement.r#gen());
    assert_ne!(original_id, replacement_id);
    assert_eq!(u64::from(replacement_id) as u32, replacement.id());
    assert_eq!(u64::from(replacement_id) >> 32, replacement.r#gen().id() as u64);
}

#[cfg(test)]
mod line_cut_tests {
    use super::LineCut;

    #[test]
    fn a_cut_keeps_the_break_and_the_fitness_of_the_line() {
        for at in [0usize, 1, 7, 1000, 1 << 20] {
            for fitness in 0..4u8 {
                assert_eq!(LineCut::of(LineCut { at, fitness }.cut()), LineCut { at, fitness });
            }
        }
    }

    #[test]
    fn the_cuts_of_a_paragraph_are_in_the_order_of_the_paragraph() {
        // the break decides, and the fitness only where the break is the same
        let cut = |at, fitness| LineCut { at, fitness }.cut();
        assert!(cut(3, 3) < cut(4, 0));
        assert!(cut(3, 0) < cut(3, 2));
        assert_ne!(cut(3, 1), cut(3, 2));
    }
}
