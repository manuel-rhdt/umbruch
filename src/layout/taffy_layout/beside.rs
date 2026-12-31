//! The floats beside the text (`float: left` and `right`) on a page.
//!
//! The galley, which the extents of the flow are read from, is laid out *without* these floats: the
//! gaps between the boxes are the margins between them and nothing else. The kernel walks a page and
//! asks the service to place the floats, and the boxes that clear or avoid them, where the text of the
//! page has come to (`LayoutService::place_float` and `place_box`). The answers come from Taffy's own
//! [`FloatContext`], with the floats that are on the page in it, so that the count of a page and its
//! layout place floats by the same code. See `docs/floats-in-paragraphs.md`.

use super::flow::starts_context;
use super::service::{paragraph_width, TreeService};
use super::window::no_height;
use super::tree::{calc, node_is_out_of_flow, shape_beside, Content, FloatBeside, Node, UmbruchTree};
use crate::layout::inline::LineShape;
use rustc_hash::FxHashMap as HashMap;
use std::rc::Rc;
use taffy::geometry::{Line, Size};
use taffy::style::AvailableSpace;
use taffy::tree::{Layout, LayoutInput, NodeId, RunMode, SizingMode};
use taffy::{Clear, FloatContext, FloatDirection, FloatInsets, LayoutPartialTree, MaybeResolve, RequestedAxis, ResolveOrZero};
use umbruch_paginate::{Beside, BoxRef, Item, PlacedBox, PlacedFloat, Scope};

/// The place of a box in the inline direction of its block formatting context, which is measured from
/// the left border edge of the box that starts the context.
#[derive(Debug, Clone, Copy)]
struct Place {
    /// The width of the context, and how far the content box of the containing block is from its edges.
    context: f32,
    insets: (f32, f32),
}

impl Place {
    fn insets(&self) -> FloatInsets {
        FloatInsets::new(self.insets.0, self.insets.1)
    }

    /// The width of the content box of the containing block.
    fn inner(&self) -> f32 {
        self.context - self.insets.0 - self.insets.1
    }
}

/// What does not depend on the page of the floats and of the boxes beside them, for one width.
#[derive(Debug, Default)]
pub(super) struct Geometry {
    /// The floats, with the widths of their margin boxes.
    floats: HashMap<NodeId, (Place, f32)>,
    boxes: HashMap<NodeId, (Place, Layout)>,
    /// Where the content boxes of the paragraphs start, and whether they are mirrored.
    paragraphs: HashMap<NodeId, (f32, bool)>,
    /// The floats in the boxes that are not split and do not contain them, from the bottom of the box.
    inner: HashMap<NodeId, Vec<PlacedFloat>>,
}

/// The lines beside the floats of a page, or that the paragraph is moved below them, or how wide a box is.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Decision {
    Shape(Vec<LineShape>),
    NoRoom,
    /// The width of the content of a box that starts a formatting context, if it is not the one that it has
    /// without floats, and how far the box is below the one in front of it if the floats move it.
    Context(Option<f32>, Option<f32>),
}

/// What a page does with its paragraphs because of the floats beside them.
pub(super) type Decisions = Vec<(NodeId, Decision)>;

fn is_block_container(tree: &UmbruchTree, id: NodeId) -> bool {
    let node = tree.node(id);
    node.content == Content::Blocks && node.style.display == taffy::Display::Block && node.columns.is_none() && !node.orthogonal
}

impl Node {
    /// Forgets what Taffy has found out about the box.
    pub(super) fn forget(&mut self) {
        self.forget_layouts();
        if let Some(limits) = &mut self.limits {
            limits.forget();
        }
    }

    /// Forgets the sizes and the layout that the box has with its style, but not how large its content is.
    pub(super) fn forget_layouts(&mut self) {
        self.cache.clear();
        self.window_cache = None;
    }

    /// Gives a box that is below the floats because its first line has no room beside them its own `clear` back.
    fn unclear(&mut self) {
        let Some(clear) = self.float_clear.take() else { return };
        self.style.clear = clear;
        if let Some(item) = self.item_style.as_mut() {
            item.clear = clear;
        }
    }
}

/// A margin that is a length.
fn plain(margin: taffy::LengthPercentageAuto) -> Option<f32> {
    let raw = margin.into_raw();
    (raw.tag() == taffy::CompactLength::LENGTH_TAG).then_some(raw.value())
}

/// The margin that two margins collapse to, if one margin can stand for them wherever they collapse
/// with others, too: if not one of them is positive and the other one negative.
fn joined(a: f32, b: f32) -> Option<f32> {
    (a * b >= 0.0).then_some(if a.abs() > b.abs() { a } else { b })
}

impl UmbruchTree<'_, '_> {
    /// Gives the margins that collapse with the one at the top of the box around them to that box. The
    /// boxes stay where they are. Taffy adds the margins up, instead of collapsing them, when it tells
    /// the floats inside where they are: they would be further down for what clears them than they are.
    pub(super) fn collapse_margins(&mut self, id: NodeId, is_root: bool) {
        if !is_root && self.margins_open(id) && !starts_context(self, id) {
            if let Some(margin) = plain(self.node(id).style.margin.top) {
                let mut found = (margin, false);
                self.take_margins(id, &mut found, false);
                // (Taffy decides from the single margins whether there is clearance: negative margins that
                // collapse with positive ones stay where they are)
                if found.0 >= 0.0 || !found.1 {
                    self.take_margins(id, &mut (margin, false), true);
                    self.node_mut(id).style.margin.top = taffy::LengthPercentageAuto::length(found.0);
                }
            }
        }
        // (an item of a flex or grid container and a float start a formatting context, too)
        let blocks = is_block_container(self, id);
        for child in self.nodes.children(id).collect::<Vec<_>>() {
            let root = !blocks || self.node(child).style.float.is_floated() || node_is_out_of_flow(self, child);
            self.collapse_margins(child, root);
        }
    }

    /// Whether the margin of the first box in `id` can collapse with the one of `id`.
    fn margins_open(&self, id: NodeId) -> bool {
        is_block_container(self, id) && !self.has_edge(id, true)
    }

    /// Whether a box has inline content, but no lines.
    pub(super) fn is_empty_text(&self, id: NodeId) -> bool {
        let node = self.node(id);
        node.content == Content::Inline
            && node.columns.is_none()
            && self.inline_ctxs.get(node.entity).is_none_or(|ifc| ifc.elements.is_empty())
    }

    /// Finds the margin that the boxes in `id` collapse to with the one at its top, and with `take` takes
    /// theirs away. Whether there is nothing in `id` that ends them. The second part of `found` is set if
    /// there are positive and negative ones: the first part is the one of the ones in front.
    fn take_margins(&mut self, id: NodeId, found: &mut (f32, bool), take: bool) -> bool {
        use crate::style::properties::specified::Break;
        let join = |margin: taffy::LengthPercentageAuto, found: &mut (f32, bool)| {
            let Some(margin) = plain(margin) else { return false };
            match joined(found.0, margin) {
                Some(joined) => found.0 = joined,
                None => found.1 = true,
            }
            !found.1
        };
        let in_flow = |id: &NodeId| {
            let style = &self.node(*id).style;
            !node_is_out_of_flow(self, *id) && !style.float.is_floated() && style.display != taffy::Display::None
        };
        let children: Vec<NodeId> = self.nodes.children(id).filter(in_flow).collect();
        for (index, &child) in children.iter().enumerate() {
            let node = self.node(child);
            let breaks = self.computed_values.get(node.entity).is_some_and(|style| style.page.break_before != Break::Auto);
            if starts_context(self, child) || node.item_style.is_some() || node.style.clear != Clear::None || breaks {
                return false;
            }
            if !join(node.style.margin.top, found) {
                return false;
            }
            if take {
                self.node_mut(child).style.margin.top = taffy::LengthPercentageAuto::length(0.0);
            }
            let empty = self.is_empty_text(child) && !self.has_edge(child, true);
            if !empty && !(self.margins_open(child) && self.take_margins(child, found, take)) || self.has_edge(child, false) {
                return false;
            }
            // (whether there is clearance depends on the margin at the top of a box that clears, collapsed
            // with the ones in front of it)
            let clears = children.get(index + 1).is_some_and(|&next| {
                let style = &self.node(next).style;
                style.clear != Clear::None && plain(style.margin.top) != Some(0.0)
            });
            let style = &self.node(child).style;
            if clears || !style.size.height.is_auto() || !no_height(style) || !join(style.margin.bottom, found) {
                return false;
            }
            if take {
                self.node_mut(child).style.margin.bottom = taffy::LengthPercentageAuto::length(0.0);
            }
        }
        true
    }

    /// Takes the floats that are items of the flow out of the layout, for one of the flow `scope`
    /// ([`Self::layout_scope`]): the floats in the cells of the table rows in it are a part of the rows. The result
    /// is what was taken out before, for [`Self::set_hidden`].
    pub(super) fn hide_floats(&mut self, scope: Option<NodeId>) -> Vec<NodeId> {
        let before: Vec<NodeId> = self.hidden.iter().map(|&(id, _)| id).collect();
        let of_cell = self.lane_floats.iter().filter(|&&(_, cell)| Some(cell) == scope).map(|&(float, _)| float);
        for float in self.flow_floats.iter().copied().chain(of_cell).collect::<Vec<_>>() {
            self.hide_float(float);
        }
        before
    }

    /// Whether a box is a float that is an item of the flow that it is in.
    pub(super) fn is_flow_float(&self, id: NodeId) -> bool {
        self.flow_floats.contains(&id) || self.lane_floats.iter().any(|&(float, _)| float == id)
    }

    fn hide_float(&mut self, id: NodeId) {
        if self.hidden.iter().all(|&(hidden, _)| hidden != id) {
            let display = std::mem::replace(&mut self.node_mut(id).style.display, taffy::Display::None);
            self.hidden.push((id, display));
        }
    }

    pub(super) fn show_float(&mut self, id: NodeId) -> bool {
        let Some(index) = self.hidden.iter().position(|&(hidden, _)| hidden == id) else { return false };
        let (_, display) = self.hidden.swap_remove(index);
        self.node_mut(id).style.display = display;
        true
    }

    /// Takes exactly these floats out of the layout.
    pub(super) fn set_hidden(&mut self, floats: &[NodeId]) {
        for (id, display) in std::mem::take(&mut self.hidden) {
            self.node_mut(id).style.display = display;
        }
        for &float in floats {
            self.hide_float(float);
        }
    }

    /// Whether there are floats in a box that are items of the flow that is laid out with `scope`.
    fn has_flow_floats(&self, id: NodeId, scope: Option<NodeId>) -> bool {
        self.nodes.children(id).any(|child| {
            let of_cell = || scope.is_some_and(|scope| self.lane_floats.contains(&(child, scope)));
            self.flow_floats.contains(&child) || of_cell() || self.has_flow_floats(child, scope)
        })
    }

    /// Forgets what the floats of another layout do to the paragraphs in `nodes`, and what was laid out
    /// beside them.
    pub(super) fn reset_floats(&mut self, nodes: &[NodeId]) {
        for &id in nodes {
            let node = self.node_mut(id);
            node.float_shape.clear();
            node.forget();
            node.float_gap = None;
            if let Some(width) = node.float_width.take() {
                node.style.size.width = width;
            }
            node.unclear();
        }
    }

    /// Takes back what an earlier layout of the formatting context of `root` has moved below the floats: the box may have been
    /// less wide.
    pub(super) fn forget_cleared(&mut self, root: NodeId) {
        for (id, path) in self.cleared.extract_if(.., |(_, path)| path[0] == root).collect::<Vec<_>>() {
            self.node_mut(id).unclear();
            self.clear_caches(&path[1..]);
            self.node_mut(id).forget();
        }
    }

    /// The paragraph goes below all the floats, because its first line has no room beside them.
    pub(super) fn clear_floats(&mut self, id: NodeId) {
        let node = self.node_mut(id);
        node.float_clear = Some(node.style.clear);
        node.style.clear = Clear::Both;
        if let Some(item) = node.item_style.as_mut() {
            item.clear = Clear::Both;
        }
    }

    /// Prepares the layout of a page or a column that has the paragraphs in `nodes`: it starts with
    /// what the paginator has found out about them.
    pub(super) fn begin_floats(&mut self, nodes: &[NodeId], decisions: &Decisions) {
        if !self.side_floats {
            return;
        }
        // (a table that is on many pages is laid out once, unless a float is beside it)
        let (kept, changed): (Vec<NodeId>, Vec<NodeId>) = nodes.iter().partition(|&&id| {
            let node = self.node(id);
            node.beyond_floats && node.float_width.is_none() && node.float_clear.is_none()
        });
        for id in kept {
            self.node_mut(id).float_gap = None;
        }
        self.reset_floats(&changed);
        for (id, decision) in decisions {
            match decision {
                Decision::Shape(shape) => self.node_mut(*id).float_shape = shape.clone(),
                Decision::NoRoom => {
                    self.cleared.retain(|(cleared, _)| cleared != id);
                    self.clear_floats(*id);
                }
                Decision::Context(width, gap) => {
                    let node = self.node_mut(*id);
                    node.float_gap = *gap;
                    let Some(mut width) = *width else { continue };
                    if node.style.box_sizing == taffy::BoxSizing::BorderBox {
                        width += (node.layout.border + node.layout.padding).horizontal_axis_sum();
                    }
                    node.float_width = Some(std::mem::replace(&mut node.style.size.width, taffy::Dimension::length(width)));
                    node.forget();
                }
            }
        }
    }

    /// Lays out a float on its own, as wide as it is in a containing block whose content is `inner` wide,
    /// without the floats in it.
    fn layout_beside(&mut self, id: NodeId, inner: f32) {
        let style = self.active_style(id).clone();
        let resolved = |length: taffy::LengthPercentageAuto| length.maybe_resolve(Some(inner), calc).unwrap_or(0.0);
        let margin = style.margin.map(resolved);
        let available = (inner - margin.left - margin.right).max(0.0);
        let nodes = self.nodes_below(id);
        let nested: Vec<NodeId> = self.hidden.iter().map(|&(float, _)| float).filter(|float| nodes.contains(float)).collect();
        let mut known = style.size.width.is_stretch().then_some(available);
        let run = |tree: &mut Self, known: Option<f32>| {
            tree.reset_floats(&nodes);
            for &id in &nodes {
                tree.node_mut(id).measured = None;
            }
            let inputs = LayoutInput {
                known_dimensions: Size { width: known, height: None },
                known_dimensions_are_definite: Size { width: true, height: true },
                parent_size: Size { width: Some(inner), height: None },
                available_space: Size { width: AvailableSpace::Definite(known.unwrap_or(available)), height: AvailableSpace::MaxContent },
                sizing_mode: SizingMode::InherentSize,
                axis: RequestedAxis::Both,
                run_mode: RunMode::PerformLayout,
                vertical_margins_are_collapsible: Line::FALSE,
            };
            tree.compute_child_layout(id, inputs).size
        };
        if !nested.is_empty() {
            // (the floats in it are part of its width)
            for &float in &nested {
                self.show_float(float);
            }
            known = Some(run(self, known).width);
            for &float in &nested {
                self.hide_float(float);
            }
        }
        let size = run(self, known);
        self.node_mut(id).layout = Layout {
            size,
            padding: style.padding.resolve_or_zero(Some(inner), calc),
            border: style.border.resolve_or_zero(Some(inner), calc),
            margin,
            ..Layout::new()
        };
    }

    /// Lays out the floats in the layout of `root`, which was made without them, and collects where the
    /// boxes are beside each other.
    pub(super) fn measure_floats(&mut self, root: NodeId) -> Geometry {
        let mut geometry = Geometry::default();
        if self.side_floats {
            self.measure_context(root, &mut geometry);
        }
        geometry
    }

    fn measure_context(&mut self, root: NodeId, found: &mut Geometry) {
        let layout = self.node(root).layout;
        if self.node(root).content == Content::Inline {
            found.paragraphs.insert(root, (layout.border.left + layout.padding.left, false));
        } else {
            self.measure_block(root, 0.0, layout.size.width, found);
        }
    }

    /// The children of a block container whose left border edge is at `left`.
    fn measure_block(&mut self, id: NodeId, left: f32, context: f32, found: &mut Geometry) {
        let layout = self.node(id).layout;
        let content = left + layout.border.left + layout.padding.left;
        let right = left + layout.size.width - layout.border.right - layout.padding.right;
        let place = Place { context, insets: (content, context - right) };
        for child in self.nodes.children(id).collect::<Vec<_>>() {
            if node_is_out_of_flow(self, child) {
                continue;
            }
            if self.node(child).style.float.is_floated() {
                let split = self.show_float(child);
                if split {
                    self.layout_beside(child, place.inner().max(0.0));
                }
                let layout = &self.node(child).layout;
                found.floats.insert(child, (place, layout.margin.left + layout.size.width + layout.margin.right));
                if split {
                    self.measure_context(child, found);
                }
                continue;
            }
            if self.node(child).style.display == taffy::Display::None {
                continue;
            }
            found.boxes.insert(child, (place, self.node(child).layout));
            let node = self.node(child);
            let blocks = is_block_container(self, child);
            if starts_context(self, child) {
                // (the items of a stack are in the flow, and each of them starts a formatting context)
                if blocks || node.content == Content::Inline || self.is_stack(child) {
                    self.measure_context(child, found);
                }
                continue;
            }
            let x = left + self.unmirrored(id, child).0;
            if node.content == Content::Inline {
                let content = x + node.layout.border.left + node.layout.padding.left;
                found.paragraphs.insert(child, (content, self.node(id).mirror_rtl));
            } else if blocks {
                let whole = node.span.as_ref().is_some_and(|span| !span.split && span.anchored.is_none());
                self.measure_block(child, x, context, found);
                if whole {
                    let mut floats = vec![];
                    self.floats_inside(child, x, -f64::from(self.node(child).layout.size.height), &mut floats);
                    found.inner.insert(child, floats);
                }
            }
        }
    }

    /// The floats in a box that does not contain them, whose top left corner is at `x` and `y`.
    fn floats_inside(&self, id: NodeId, x: f32, y: f64, found: &mut Vec<PlacedFloat>) {
        for child in self.nodes.children(id) {
            let node = self.node(child);
            if node_is_out_of_flow(self, child) || node.style.display == taffy::Display::None {
                continue;
            }
            let layout = &node.layout;
            let (inside, margin_left, margin_right) = self.unmirrored(id, child);
            let (left, top) = (x + inside, y + f64::from(layout.location.y));
            if node.style.float.is_floated() {
                found.push(PlacedFloat {
                    node: self.nodes.box_ref(child),
                    left: left - margin_left,
                    right: left + layout.size.width + margin_right,
                    top: top - f64::from(layout.margin.top),
                    bottom: top + f64::from(layout.size.height + layout.margin.bottom),
                });
            } else if is_block_container(self, child) && !starts_context(self, child) {
                self.floats_inside(child, left, top, found);
            }
        }
    }
}

/// The height `y` that Taffy found, with the precision of the kernel.
fn exact(y: f32, at: f64, placed: &[PlacedFloat]) -> f64 {
    if y == at as f32 {
        return at;
    }
    placed.iter().map(|float| float.bottom).find(|&bottom| bottom as f32 == y).unwrap_or(f64::from(y))
}

impl TreeService<'_, '_, '_> {
    fn geometry(&mut self, scope: Scope) -> Rc<Geometry> {
        match scope.root {
            None => self.galley(scope.inline).geometry.clone(),
            Some(root) => self.subtree(root, scope.inline).geometry.clone(),
        }
    }

    /// Taffy's context of the floats that are on the page.
    fn context(&self, geometry: &Geometry, width: f32, placed: &[PlacedFloat]) -> FloatContext {
        let mut context = FloatContext::new();
        context.set_width(width);
        for float in placed {
            let id = self.tree.nodes.id_for_box(float.node);
            let Some(&(place, width)) = geometry.floats.get(&id) else { continue };
            let size = Size { width, height: ((float.bottom - float.top) as f32).max(0.0) };
            context.place_floated_box(0, size, float.top as f32, place.insets(), self.direction(id), Clear::None);
        }
        context
    }

    fn direction(&self, float: NodeId) -> FloatDirection {
        self.tree.node(float).style.float.float_direction().unwrap_or(FloatDirection::Left)
    }

    pub(super) fn place_float_on(&mut self, scope: Scope, float: BoxRef, placed: &[PlacedFloat], at: f64) -> PlacedFloat {
        let geometry = self.geometry(scope);
        let id = self.tree.nodes.id_for_box(float);
        let Some(&(place, width)) = geometry.floats.get(&id) else {
            return PlacedFloat { node: float, left: 0.0, right: 0.0, top: at, bottom: at };
        };
        let mut context = self.context(&geometry, place.context, placed);
        // (No float in front of it starts below it, so there is more room beside it further down, and its
        // height does not matter.)
        let clear = self.tree.node(id).style.clear;
        let point = context.place_floated_box(0, Size { width, height: 1.0 }, at as f32, place.insets(), self.direction(id), clear);
        let top = exact(point.y, at, placed);
        PlacedFloat { node: float, left: point.x, right: point.x + width, top, bottom: top }
    }

    pub(super) fn place_box_on(&mut self, scope: Scope, node: BoxRef, placed: &[PlacedFloat], at: f64) -> PlacedBox {
        let unmoved = PlacedBox { top: at, inline: None, no_room: false };
        let id = self.tree.nodes.id_for_box(node);
        // (a box that a page starts inside of has no floats beside it, but may have had some where the
        // galley or the box around it was narrower)
        if placed.is_empty() {
            return unmoved;
        }
        let geometry = self.geometry(scope);
        let Some(&(place, layout)) = geometry.boxes.get(&id) else { return unmoved };
        let context = self.context(&geometry, place.context, placed);
        if starts_context(self.tree, id) {
            return self.place_context(node, id, (place, layout), &context, placed, at);
        }
        let clear = self.tree.node(id).float_clear.unwrap_or(self.tree.node(id).style.clear);
        let cleared = context.cleared_threshold(clear).map_or(at, |bottom| exact(bottom, at, placed));
        let top = at.max(cleared);
        // A first line that has no room beside the floats goes below them.
        if self.tree.node(id).content == Content::Inline {
            let entity = self.tree.node(id).entity;
            let (width, _) = self.width_of(scope, id);
            let line = top + f64::from(layout.border.top + layout.padding.top);
            let room: Vec<PlacedFloat> = placed
                .iter()
                .map(|float| PlacedFloat { top: float.top - line, bottom: float.bottom - line, ..*float })
                .collect();
            let first = self.shape_beside_room(&geometry, id, &room, width, 1.0).first().copied();
            let piece = self.tree.inline_ctxs.get(entity).map_or(0.0, |ifc| ifc.view(self.tree.break_points).first_piece_width().to_px());
            if first.is_some_and(|first| piece > width - first.reduction.to_px() + 0.01 && piece <= width + 0.01) {
                let top = placed.iter().map(|float| float.bottom).fold(top, f64::max);
                return PlacedBox { top, inline: None, no_room: true };
            }
        }
        PlacedBox { top, ..unmoved }
    }

    fn width_of(&mut self, scope: Scope, id: NodeId) -> (f32, f32) {
        let known = match scope.root {
            None => self.galley(scope.inline).lines.get(&id).copied(),
            Some(root) => self.subtree(root, scope.inline).lines.get(&id).copied(),
        };
        known.unwrap_or_else(|| paragraph_width(self.tree, id))
    }

    /// A box that starts a formatting context is beside the floats, if it is not wider than the room
    /// there, and else below them (`compute_block_layout` of Taffy does the same).
    #[allow(clippy::too_many_arguments)]
    fn place_context(
        &mut self,
        node: BoxRef,
        id: NodeId,
        (place, layout): (Place, Layout),
        context: &FloatContext,
        placed: &[PlacedFloat],
        at: f64,
    ) -> PlacedBox {
        let inner = place.inner();
        let this = self.tree.node(id);
        let style = this.style.clone();
        let (table, replaced) = (this.content == Content::Table, this.content == Content::Replaced);
        let edges = (layout.border + layout.padding).horizontal_axis_sum();
        let border_box = |size: f32| if style.box_sizing == taffy::BoxSizing::ContentBox { size + edges } else { size };
        let resolve = |size: taffy::Dimension| size.maybe_resolve(Some(inner), calc).map(border_box);
        let (min, max) = (style.min_size.width.maybe_resolve(Some(inner), calc), style.max_size.width.maybe_resolve(Some(inner), calc));
        let (min, max) = (min.map(border_box), max.map(border_box));
        let own = resolve(style.size.width).or((!style.size.width.is_auto() || replaced).then_some(layout.size.width));
        let margin = |length: taffy::LengthPercentageAuto| length.maybe_resolve(Some(inner), calc).unwrap_or(0.0);
        let margins = FloatInsets::new(margin(style.margin.left), margin(style.margin.right));
        let least = -(margins.left + margins.right);
        let width_for = |stretch: f32| {
            let width = own.unwrap_or(stretch.max(least).max(0.0));
            let width = max.map_or(width, |max| width.min(max));
            min.map_or(width, |min| width.max(min)).max(edges)
        };
        // the width of its content where it is `stretch` wide, if that is not what the layout without
        // floats has
        let inline_for = |stretch: f32| {
            let width = width_for(stretch);
            let same = (width - layout.size.width).abs() < 0.01 || (table && layout.size.width <= width);
            (own.is_none() && !same).then_some((width - edges).max(0.0))
        };
        let height = |size: Option<f32>| size.unwrap_or(0.0);
        let least_height = height(style.size.height.maybe_resolve(None::<f32>, calc))
            .max(height(style.min_size.height.maybe_resolve(None::<f32>, calc)))
            .max((layout.border + layout.padding).vertical_axis_sum());
        let find = |height: f32, after| {
            context.find_bfc_slot(at as f32, height, place.insets(), margins, taffy::Direction::Ltr, style.clear, after)
        };
        const TOLERANCE: f32 = 0.001;
        let mut after = None;
        let slot = 'found: loop {
            let mut slot = find(least_height, after);
            let Some(segment) = slot.segment_id else { break slot };
            let mut stretch = slot.stretch_width;
            while width_for(slot.stretch_width) <= slot.border_width + TOLERANCE {
                if slot.height == f32::INFINITY {
                    break 'found slot;
                }
                let inline = inline_for(slot.stretch_width);
                let height = if inline.is_some() || self.tree.has_flow_floats(id, self.scope_below(id)) {
                    let content = self.context_height(node, inline.unwrap_or(layout.size.width - edges));
                    let edges = (layout.border + layout.padding).vertical_axis_sum();
                    if style.size.height.is_auto() { content + edges } else { layout.size.height }
                } else {
                    layout.size.height
                };
                if height <= slot.height {
                    break 'found slot;
                }
                slot = find(height.max(least_height), after);
                if width_for(slot.stretch_width) <= slot.border_width + TOLERANCE && slot.stretch_width >= stretch {
                    break 'found slot;
                }
                stretch = slot.stretch_width;
            }
            after = Some(segment);
        };
        let inline = inline_for(slot.stretch_width);
        let top = exact(slot.y, at, placed);
        let no_room = top > at && placed.iter().all(|float| float.bottom <= top);
        PlacedBox { top, inline, no_room }
    }

    /// How high the containers with columns in a box are that are split over pages, which have no height
    /// in a layout that is not of a page.
    fn columns_height(&mut self, node: BoxRef, inline: f32) -> f32 {
        let scope = Scope { root: Some(node), inline };
        let mut height = 0.0;
        for (id, edges) in self.subtree(node, inline).containers.edges.clone() {
            // (an item with columns is laid out with its container)
            if self.tree.node(id).columns.is_none() || self.tree.node(id).lane.is_some() {
                continue;
            }
            let container = self.tree.nodes.box_ref(id);
            // (more than any page has: the container ends in the fragment)
            let whole = umbruch_paginate::LayoutService::fragment(self, container, None, scope, umbruch_paginate::Room::page(1.0e6));
            height += whole.last().map_or(0.0, |fragment| fragment.used as f32 - edges.top - edges.bottom);
        }
        height
    }

    /// How high the content of a box is where it is `inline` wide, without the floats beside the text.
    pub(super) fn content_height(&mut self, node: BoxRef, inline: f32) -> f32 {
        let columns = self.columns_height(node, inline);
        self.subtree(node, inline).content_extent as f32 + columns
    }

    /// How high the content of a box is, with the floats in it, where it is `inline` wide.
    fn context_height(&mut self, node: BoxRef, inline: f32) -> f32 {
        let id = self.tree.nodes.id_for_box(node);
        let scope = self.scope_below(id);
        if !self.tree.has_flow_floats(id, scope) {
            return self.content_height(node, inline);
        }
        let columns = self.columns_height(node, inline);
        let key = (node.0, inline.to_bits());
        if let Some(&height) = self.context_heights.get(&key) {
            return height;
        }
        let nodes = self.tree.nodes_below(id);
        let hidden = self.tree.hide_floats(scope);
        for &below in &nodes {
            self.tree.show_float(below);
        }
        self.tree.reset_floats(&nodes);
        let scope_before = std::mem::replace(&mut self.tree.layout_scope, scope);
        self.tree.layout_subtree(id, inline, &self.flow.parents);
        self.tree.layout_scope = scope_before;
        let layout = &self.tree.node(id).layout;
        let height = layout.size.height - (layout.border + layout.padding).vertical_axis_sum() + columns;
        self.tree.set_hidden(&hidden);
        self.tree.reset_floats(&nodes);
        self.context_heights.insert(key, height);
        height
    }

    /// What the floats of `room` take of the lines of a paragraph that is `width` wide, up to `rows` rows.
    fn shape_beside_room(&self, geometry: &Geometry, id: NodeId, room: &[PlacedFloat], width: f32, rows: f32) -> Vec<LineShape> {
        let entity = self.tree.node(id).entity;
        let strut = self.tree.inline_ctxs.get(entity).map_or(0.0, |ifc| ifc.strut.0.to_px() + ifc.strut.1.to_px());
        // (with `line-height: 0` there are no rows)
        let (Some(&(left, mirrored)), true) = (geometry.paragraphs.get(&id), strut > 0.0) else { return vec![] };
        let floats: Vec<FloatBeside> = room
            .iter()
            .map(|float| {
                let id = self.tree.nodes.id_for_box(float.node);
                FloatBeside {
                    left: float.left - left,
                    right: float.right - left,
                    top: float.top as f32,
                    bottom: float.bottom as f32,
                    at_left: self.direction(id) == FloatDirection::Left,
                }
            })
            .filter(|float| float.right > 0.0 && float.left < width && float.bottom > 0.0)
            .collect();
        shape_beside(&floats, width, rows, strut, mirrored)
    }

    /// The shape of the lines of a paragraph, from its start, that has the floats `room` beside it.
    pub(super) fn shape_in(&mut self, scope: Scope, id: NodeId, room: &[PlacedFloat]) -> Vec<LineShape> {
        if room.is_empty() {
            return vec![];
        }
        let geometry = self.geometry(scope);
        let (width, _) = self.width_of(scope, id);
        self.shape_beside_room(&geometry, id, room, width, f32::INFINITY)
    }

    pub(super) fn floats_in_box(&mut self, scope: Scope, node: BoxRef) -> Vec<PlacedFloat> {
        let id = self.tree.nodes.id_for_box(node);
        self.geometry(scope).inner.get(&id).cloned().unwrap_or_default()
    }

    /// What the kernel says that a page does (`Kernel::beside`), for the layout of the page.
    pub(super) fn decisions(&mut self, items: &[Item], beside: &[Beside]) -> Decisions {
        let mut found = vec![];
        for entries in beside.chunk_by(|a, b| a.item == b.item) {
            match items[entries[0].item] {
                Item::Paragraph { id, .. } => {
                    let node = self.flow.paragraphs[id.0 as usize];
                    let room: Vec<PlacedFloat> = entries.iter().filter_map(|entry| entry.float).collect();
                    let shape = self.shape_in(entries[0].scope, node, &room);
                    found.push((node, Decision::Shape(shape)));
                }
                Item::Enter { node } => {
                    let id = self.tree.nodes.id_for_box(node);
                    let inline = entries[0].inline.filter(|_| self.tree.node(id).content == Content::Blocks);
                    // (a box that the page cuts is less high than it is for the paginator, and might have room
                    // beside the floats)
                    let below = entries[0].no_room;
                    found.push((id, Decision::Context(inline, entries[0].gap.filter(|_| !below).map(|gap| gap as f32))));
                    if below {
                        found.push((id, Decision::NoRoom));
                    }
                }
                Item::Clear { node } => found.push((self.tree.nodes.id_for_box(node), Decision::NoRoom)),
                _ => {}
            }
        }
        found
    }
}
