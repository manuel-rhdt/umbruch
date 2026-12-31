//! Boxes that have a height of their own (`height`, `max-height`, `aspect-ratio`) and are split over pages and columns.
//!
//! The parts of such a box are together as high as the box (css-break-4, 5.3): where it is cut it goes down to the end of the
//! page, and all of that counts for its height. What is in it is split like the content of any other box. Content that is
//! higher than the box goes on on the next pages, and what follows the box is directly behind the box, beside that.
//!
//! - **A box of its own.** The box is a container of the flow that it is in with one lane, like a flex container with one item
//!   that has a height ([`super::lines`]): the container and the item are the same box ([`Node::is_own_lane`]). A fragment of it has
//!   a part of its content and a part of its height, and there is another one until both have come to their end ([`BoxEnd`]).
//! - **The boxes around everything.** The root, the body, and a box that is all that there is in the body are often as high as
//!   the page (`html, body { height: 100% }`). They are in the flow of the pages like boxes without a height, since only that
//!   has page names. These are the *open* boxes of the flow ([`super::flow::Flow::open`]). They end
//!   where their own height does, though their content goes on ([`OpenHeights`]).
//! - **What stays whole.** A box that is at most half as high as the page, a monolithic one, and one with nothing in it, as
//!   long as a page has room for it (`docs/pagination.md`, "Boxes that have a height").
//! - **Percentages.** A box is laid out in parts without its height. The boxes in it whose height is a percentage of it are as
//!   high as they are in the layout as a whole ([`Fit::Height`]). For the open boxes the percentages are lengths already then
//!   ([`UmbruchTree::settle_percentages_in`]).

use super::Writer;
use super::flow::{Fit, Flow};
use super::lines::BoxEnd;
use super::tree::{Content, Node, UmbruchTree, calc, node_is_out_of_flow};
use taffy::geometry::Rect;
use taffy::prelude::NodeId;
use taffy::style::{BoxSizing, CompactLength, Dimension, LengthPercentageAuto};
use taffy::{MaybeResolve, ResolveOrZero};
use rustc_hash::FxHashMap as HashMap;
use crate::style::properties::computed::LineHeight;
use std::rc::Rc;

/// A length, if it is one.
fn length(value: CompactLength) -> Option<f32> {
    (value.tag() == CompactLength::LENGTH_TAG).then(|| value.value())
}

fn is_percentage(value: CompactLength) -> bool {
    value.uses_percentage()
}

impl Node {
    /// The height of the content box, if the box says it as a length.
    fn content_height(&self) -> Option<f32> {
        self.content_box(length(self.style.size.height.into_raw())?)
    }

    /// The height of the content box, if the size of the box is `height`.
    fn content_box(&self, height: f32) -> Option<f32> {
        let style = &self.style;
        let Rect { top, bottom, .. } = style.padding;
        let edges = [top, bottom, style.border.top, style.border.bottom].map(|edge| length(edge.into_raw()));
        match style.box_sizing {
            BoxSizing::ContentBox => Some(height),
            BoxSizing::BorderBox => edges.into_iter().sum::<Option<f32>>().map(|edges| (height - edges).max(0.0)),
        }
    }
}

/// The size of a box in the layout as a whole, where a part of it has the same.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Fitted {
    pub width: Option<f32>,
    pub height: Option<f32>,
}

impl UmbruchTree<'_, '_> {
    /// Whether a box is not to be split as long as there is a page that has room for it: its size does not depend on its content
    /// (`contain: size`), or it is a scroll container with a height, which shows a part of its content as a window does. (One that
    /// is as high as its content does not scroll. It is split, like a listing with `overflow-x: auto`.)
    /// https://www.w3.org/TR/css-contain-1/#containment-size, https://drafts.csswg.org/css-break-4/#possible-breaks
    pub(super) fn is_monolithic(&self, id: NodeId) -> bool {
        let node = self.node(id);
        let scrolls = matches!(node.style.overflow.y, taffy::Overflow::Hidden | taffy::Overflow::Scroll);
        (scrolls && !node.style.size.height.is_auto() && node.content != Content::Replaced)
            || self.computed_values.get(node.entity).is_some_and(|style| style.page.contain.size)
    }

    /// Whether a box may be higher than its content because of its `min-height`. The flow is made before anything is laid out:
    /// a box that has more text than there is room for in the least height is none for sure.
    pub(super) fn may_exceed_content(&self, id: NodeId) -> bool {
        let node = self.node(id);
        length(node.style.min_size.height.into_raw())
            .and_then(|height| node.content_box(height))
            .is_some_and(|height| height > 0.0 && self.least_height(id, height) < height)
    }

    /// The content of a box is at least this high, or higher than `enough`: only the lines of text count, as many as there are
    /// if they are as wide as the page.
    fn least_height(&self, id: NodeId, enough: f32) -> f32 {
        let node = self.node(id);
        match node.content {
            Content::Inline => {
                let Some((style, ifc)) = self.computed_values.get(node.entity).zip(self.inline_ctxs.get(node.entity)) else { return 0.0 };
                let font_size = style.sizing.font_size;
                let line = match style.sizing.line_height {
                    LineHeight::Normal => font_size.to_px(),
                    LineHeight::LengthPercentage(height) => height.absolute(font_size).to_px(),
                };
                let advance = ifc.view(self.break_points).break_points.last().map_or(0.0, |last| last.advance_before.to_px());
                if advance > 0.0 { line * (advance / self.fallback_line_width.max(1.0)).max(1.0) } else { 0.0 }
            }
            Content::Blocks if !node.orthogonal && node.columns.is_none() => {
                let below = node.style.display == taffy::Display::Block || self.is_stack(id);
                let mut height = 0.0_f32;
                for kid in self.nodes.children(id).filter(|&kid| !node_is_out_of_flow(self, kid)) {
                    if self.node(kid).style.float.is_floated() || self.node(kid).style.display == taffy::Display::None {
                        continue;
                    }
                    let kid = self.least_height(kid, enough);
                    height = if below { height + kid } else { height.max(kid) };
                    if height >= enough {
                        break;
                    }
                }
                height
            }
            Content::Blocks | Content::Replaced | Content::Table => 0.0,
        }
    }

    /// Whether the height of a box is a percentage of the one that it is in, or its least or its greatest one.
    pub(super) fn has_percent_height(&self, id: NodeId) -> bool {
        let style = &self.node(id).style;
        [style.size.height.into_raw(), style.min_size.height.into_raw(), style.max_size.height.into_raw()]
            .into_iter()
            .any(is_percentage)
    }

    /// The sizes of these boxes as they are laid out now.
    pub(super) fn fitted_sizes<'f>(&self, fits: impl Iterator<Item = &'f Fit>) -> Rc<HashMap<NodeId, Fitted>> {
        let mut sizes: HashMap<NodeId, Fitted> = HashMap::default();
        for &fit in fits {
            let size = self.node(fit.id()).layout.size;
            let fitted = sizes.entry(fit.id()).or_default();
            match fit {
                Fit::Width(_) => fitted.width = Some(size.width),
                Fit::Height(_) => fitted.height = Some(size.height),
            }
        }
        Rc::new(sizes)
    }

    /// Whether an item that is split has a height that is not the one of its content.
    pub(super) fn is_as_high_as_it_says(&self, item: NodeId) -> bool {
        let node = self.node(item);
        node.lane.as_ref().is_some_and(|lane| lane.fixed) && !node.style.size.height.is_auto()
    }

    /// The margin at the bottom of the last box in this one, and of the ones that it collapses with.
    pub(super) fn margin_at_the_end(&self, id: NodeId) -> f32 {
        let is_in_flow = |&kid: &NodeId| {
            !node_is_out_of_flow(self, kid) && !self.node(kid).style.float.is_floated() && self.node(kid).style.display != taffy::Display::None
        };
        let mut kids = self.nodes.children(id);
        let Some(last) = kids.rfind(is_in_flow).filter(|_| self.node(id).content == Content::Blocks) else { return 0.0 };
        let node = self.node(last);
        let is_open = node.style.size.height.is_auto() && super::window::no_height(&node.style) && !self.has_edge(last, false);
        let is_open = is_open && !super::flow::starts_context(self, last);
        node.layout.margin.bottom.max(if is_open { self.margin_at_the_end(last) } else { 0.0 })
    }

    /// Whether there is text in a paragraph, or anything else that has a line.
    pub(super) fn has_lines(&self, paragraph: NodeId) -> bool {
        let ifc = self.inline_ctxs.get(self.node(paragraph).entity);
        ifc.is_some_and(|ifc| !ifc.view(self.break_points).break_points.is_empty())
    }

    /// Takes the percentages from the heights of the boxes in block containers whose height is the one of their content:
    /// they mean `auto` there (CSS 2.1, 10.5), and the box is split like any other.
    pub(super) fn drop_indefinite_heights(&mut self) {
        // (a box comes after the ones that it is in)
        let ids: Vec<NodeId> = self.nodes.ids().collect();
        for id in ids {
            let node = self.node(id);
            let in_blocks = node.content == Content::Blocks && node.style.display == taffy::Display::Block && node.columns.is_none();
            let is_known = !node.style.size.height.is_auto()
                || node.style.aspect_ratio.is_some()
                || node.is_item
                || node.orthogonal
                || node.flow.is_vertical()
                || node_is_out_of_flow(self, id)
                || self.computed_values.get(node.entity).is_none_or(|style| {
                    use crate::style::properties::specified::Display;
                    matches!(style.box_.display, Display::TableRow | Display::TableCell | Display::TableCaption)
                });
            if !in_blocks || is_known {
                continue;
            }
            for kid in self.nodes.children(id).collect::<Vec<_>>() {
                let node = self.node(kid);
                if node_is_out_of_flow(self, kid) || node.content == Content::Replaced || node.orthogonal {
                    continue;
                }
                let style = &mut self.node_mut(kid).style;
                if is_percentage(style.size.height.into_raw()) {
                    style.size.height = Dimension::auto();
                }
                for limit in [&mut style.min_size.height, &mut style.max_size.height] {
                    if is_percentage((*limit).into_raw()) {
                        *limit = LengthPercentageAuto::auto();
                    }
                }
            }
        }
    }

    /// Makes lengths of the heights in a box that are percentages of its height, if that is a length. (The ones of the items of
    /// a grid are percentages of the rows that they are in.)
    fn settle_percentages_in(&mut self, id: NodeId) {
        if self.node(id).style.display == taffy::Display::Grid {
            return;
        }
        let Some(height) = self.node(id).content_height() else { return };
        for kid in self.nodes.children(id).collect::<Vec<_>>() {
            if node_is_out_of_flow(self, kid) || self.node(kid).orthogonal {
                continue;
            }
            let style = &mut self.node_mut(kid).style;
            let size = style.size.height;
            if is_percentage(size.into_raw()) {
                style.size.height = size.maybe_resolve(Some(height), calc).map_or(size, Dimension::length);
            }
            for limit in [&mut style.min_size.height, &mut style.max_size.height] {
                if is_percentage((*limit).into_raw()) {
                    *limit = (*limit).maybe_resolve(Some(height), calc).map_or(*limit, |height| LengthPercentageAuto::length(height));
                }
            }
        }
    }

    /// Whether one of the boxes around everything has a height, so that it can end above the end of the text.
    pub(super) fn has_open_height(&self) -> bool {
        let mut open = self.flow.iter().flat_map(|flow| &flow.open);
        open.any(|&id| !self.node(id).style.size.height.is_auto() || !self.node(id).style.max_size.height.is_auto())
    }

    /// The same for the boxes around everything (`open`), which are laid out without a height where a page cuts them.
    pub(super) fn settle_open_heights(&mut self, open: &[NodeId]) {
        let Some(root) = self.flow.as_ref().map(|flow| flow.root) else { return };
        for &id in open {
            // (the height of the page is what a percentage of the root is of)
            let size = self.node(id).style.size.height;
            if let Some(height) = size.maybe_resolve(Some(self.icb_height), calc).filter(|_| id == root) {
                self.node_mut(id).style.size.height = Dimension::length(height);
            }
            self.settle_percentages_in(id);
        }
    }
}

/// Where the open boxes end that have a height, and with them the boxes around them that have none.
#[derive(Default)]
pub(super) struct OpenHeights {
    /// The boxes from the innermost one that has a height to the root.
    boxes: Vec<NodeId>,
    /// What is left of the heights behind the pages that are written.
    left: HashMap<NodeId, f32>,
}

impl OpenHeights {
    pub fn new(flow: &Flow, slot: impl Fn(NodeId) -> usize) -> Self {
        let innermost = flow.open.last().copied();
        let boxes = std::iter::successors(innermost, |&id| flow.parents[slot(id)].filter(|_| id != flow.root)).collect();
        OpenHeights { boxes, left: HashMap::default() }
    }
}

impl Writer<'_, '_> {
    /// The edges at the bottom of a box, which a part of it that is cut there has not in its layout: the padding and the border.
    fn bottom_edges(&self, id: NodeId) -> (f32, f32) {
        let (layout, style) = (self.layout_of(id), &self.node(id).style);
        let width = Some(layout.size.width + layout.margin.horizontal_axis_sum());
        (style.padding.bottom.resolve_or_zero(width, calc), style.border.bottom.resolve_or_zero(width, calc))
    }

    /// The height that a box says it has, at the most.
    fn stated_height(&self, id: NodeId) -> Option<f32> {
        let (layout, style) = (self.layout_of(id), &self.node(id).style);
        let width = Some(layout.size.width + layout.margin.horizontal_axis_sum());
        let edges = match style.box_sizing {
            BoxSizing::BorderBox => 0.0,
            BoxSizing::ContentBox => {
                style.padding.resolve_or_zero(width, calc).vertical_axis_sum() + style.border.resolve_or_zero(width, calc).vertical_axis_sum()
            }
        };
        let (height, greatest) = (length(style.size.height.into_raw()), length(style.max_size.height.into_raw()));
        let height = height.into_iter().chain(greatest).reduce(f32::min)?;
        Some(height.max(length(style.min_size.height.into_raw()).unwrap_or(0.0)) + edges)
    }

    /// How far below its top on the page an open box ends because of its height, or because of the one of the box in it.
    fn open_bottom(&self, index: usize) -> Option<f32> {
        let id = self.open_heights.boxes[index];
        if let Some(&left) = self.open_heights.left.get(&id) {
            return Some(left);
        }
        if let Some(height) = self.stated_height(id) {
            return Some(height);
        }
        // (one that has a least height is as high as its content then)
        let inner = index.checked_sub(1).filter(|_| super::window::no_height(&self.node(id).style))?;
        let bottom = self.open_bottom(inner)?;
        if bottom <= 0.0 {
            return Some(0.0);
        }
        let (padding, border) = self.bottom_edges(id);
        Some(self.layout_of(self.open_heights.boxes[inner]).location.y + bottom + padding + border)
    }

    /// Where an open box ends that is cut, if its content goes on below its height. `room` is what the page has for it.
    pub(super) fn open_end(&mut self, id: NodeId, room: f32, (open_start, open_end): (bool, bool)) -> Option<BoxEnd> {
        let index = self.open_heights.boxes.iter().position(|&open| open == id).filter(|_| open_start || open_end)?;
        let bottom = self.open_bottom(index)?;
        let end = BoxEnd::new(bottom, room, !open_start);
        if self.stated_height(id).is_some() {
            let left = if end == BoxEnd::Behind { bottom - room } else { 0.0 };
            self.open_heights.left.insert(id, left);
        }
        match end {
            BoxEnd::Behind => None,
            // (the content of a box with a greatest height may be lower than that)
            BoxEnd::At(bottom) if !open_end && self.node(id).style.size.height.is_auto() && bottom >= self.layout_of(id).size.height => None,
            end => Some(end),
        }
    }

    /// The edges at the bottom of an open box that ends on the page though its content goes on.
    pub(super) fn edges_at_open_end(&self, id: NodeId, open_end: bool) -> Option<(f32, f32)> {
        (open_end && self.open_heights.boxes.contains(&id)).then(|| self.bottom_edges(id))
    }
}
