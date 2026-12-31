//! `min-content`, `max-content`, `fit-content` and `stretch` as `min-width`, `max-width`, `min-height`
//! and `max-height`. <https://www.w3.org/TR/css-sizing-3/#sizing-values>
//!
//! Taffy has lengths and percentages for these properties and no keywords. So a box with a keyword is
//! measured without its limits, and its style gets what the keyword comes to.
//!
//! In the inline axis this is the same wherever the box is: it is done once, before the first layout,
//! from the inside out ([`UmbruchTree::resolve_limits`]). `stretch` and `fit-content` depend on the room
//! that the box has and become a `calc()` with a percentage.
//!
//! In the block axis the three keywords for the content are the height that the content has at the width of
//! the box, which only a layout finds out. A box in a block container that has a height finds it out when
//! it is laid out ([`UmbruchTree::limit_height`]); the container takes the height that comes out. The
//! other containers want to know the limits before: they are laid out, and laid out again if a limit was
//! not what it is ([`UmbruchTree::settle_heights`]).

use super::style::from_calc;
use super::tree::{Content, UmbruchTree, calc, transpose_input};
use crate::layout::writing_mode::Flow;
use crate::style::properties::calc::{Bits, Calc, MathFunction, Node as CalcNode, Range};
use crate::style::properties::computed::{ComputedValues, GenericSize, SizingKeyword};
use crate::style::properties::specified::Unit;
use taffy::geometry::Size;
use taffy::prelude::{Line, NodeId};
use taffy::style::{AvailableSpace, BoxSizing, CompactLength, Dimension, LengthPercentageAuto};
use taffy::{LayoutInput, LayoutOutput, MaybeMath, MaybeResolve, ResolveOrZero, RequestedAxis, RunMode, SizingMode};

/// How often a container is laid out again for the heights of the content of its boxes.
const MAX_PASSES: usize = 3;

/// The keywords in the limits of a box, in its own axes: `width` is the inline axis.
#[derive(Debug, Clone, Default)]
pub(super) struct Limits {
    min: Size<Option<SizingKeyword>>,
    max: Size<Option<SizingKeyword>>,
    settled_by: SettledBy,
    /// What `fit-content` comes to in the inline axis where the box is made as narrow and as wide as can be.
    fits: Option<[LengthPercentageAuto; 2]>,
    /// The heights of the content, and the widths that they are for (of the box and of what it is in).
    measured: Vec<([Option<f32>; 2], f32)>,
}

/// The heights that a box in a block container is laid out with, if its content limits its height.
#[derive(Clone, Copy)]
pub(super) struct Heights {
    /// The height of the content box that percentages in the box are of, if the box does not end up with it.
    percent: Option<f32>,
    /// The height of the content as a limit.
    content: LengthPercentageAuto,
}

/// Who finds out how high the content of a box with a keyword in the block axis is.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum SettledBy {
    /// Nobody: the box is as high as its content whatever the limit is, or the keyword is a length
    /// already.
    #[default]
    Nobody,
    /// The box itself: it has a height, and its container takes the one that it comes out with.
    Itself,
    /// The container: a flex or grid container, or the containing block of an absolutely positioned box.
    Container,
}

impl Limits {
    /// The keywords in the style of a box with this flow, if there are any.
    pub(super) fn of(style: &ComputedValues, flow: Flow) -> Option<Box<Self>> {
        let position = &style.position;
        let keyword = |size: GenericSize| match size {
            GenericSize::Keyword(keyword) => Some(keyword),
            _ => None,
        };
        let sizes = |width, height| {
            let (width, height) = flow.swap((keyword(width), keyword(height)));
            Size { width, height }
        };
        let min = sizes(position.min_width, position.min_height);
        let max = sizes(position.max_width, position.max_height);
        let any = [min.width, min.height, max.width, max.height].iter().any(Option::is_some);
        any.then(|| Box::new(Limits { min, max, settled_by: SettledBy::Nobody, fits: None, measured: vec![] }))
    }

    pub(super) fn forget(&mut self) {
        self.measured.clear();
    }

    /// Whether the content of the box can limit how high its container makes it.
    pub(super) fn stops_stretching(&self) -> bool {
        self.settled_by == SettledBy::Container && self.max.height.is_some()
    }
}

/// Whether a keyword is about the content of the box in its block axis.
fn of_content(keyword: Option<SizingKeyword>) -> bool {
    keyword.is_some_and(|keyword| keyword != SizingKeyword::Stretch)
}

/// A length, a percentage or a `calc()` of a Taffy style as a part of a calculation. (`auto` is 0.)
fn term(length: CompactLength) -> Option<CalcNode> {
    match length.tag() {
        CompactLength::LENGTH_TAG if length.value() != 0.0 => Some(pixels(length.value())),
        CompactLength::PERCENT_TAG => Some(CalcNode::Percentage(Bits(length.value()))),
        // SAFETY: as in `calc`
        _ if length.is_plain_calc() => Some(unsafe { Calc::from_ptr(length.calc_value().ptr()) }.node().clone()),
        _ => None,
    }
}

fn pixels(length: f32) -> CalcNode {
    CalcNode::Length(Bits(length), Unit::Px)
}

/// The value of a limit that is a calculation.
fn limit(value: CalcNode) -> LengthPercentageAuto {
    let value = Calc::new(value, Range::NonNegative);
    if value.contains_percentage() { from_calc(value).into() } else { LengthPercentageAuto::length(value.resolve(0.0)) }
}

/// A limit of a box in one of its axes. `edges` are the padding and the border there, and `content` is how
/// large the content can be made: the smallest and the largest border box, with percentages of nothing.
fn resolve(
    keyword: SizingKeyword,
    box_sizing: BoxSizing,
    edges: &[CompactLength],
    margins: &[CompactLength],
    content: (f32, f32),
) -> LengthPercentageAuto {
    let content_box = box_sizing == BoxSizing::ContentBox;
    let edges: Vec<CalcNode> = edges.iter().filter_map(|&edge| term(edge)).collect();
    let extras: f32 = edges.iter().map(|edge| edge.eval(0.0)).sum();
    let sized = |border_box: f32| {
        let inner = pixels((border_box - extras).max(0.0));
        if content_box { inner } else { CalcNode::Sum(std::iter::once(inner).chain(edges.iter().cloned()).collect()) }
    };
    // (as wide as the containing block, without the margins)
    let stretched = || {
        let taken = margins.iter().filter_map(|&margin| term(margin)).chain(edges.iter().filter(|_| content_box).cloned());
        let whole = CalcNode::Percentage(Bits(1.0));
        CalcNode::Sum(std::iter::once(whole).chain(taken.map(|part| CalcNode::Negate(Box::new(part)))).collect())
    };
    limit(match keyword {
        SizingKeyword::MinContent => sized(content.0),
        SizingKeyword::MaxContent | SizingKeyword::Content => sized(content.1),
        SizingKeyword::Stretch => stretched(),
        SizingKeyword::FitContent => {
            CalcNode::Function(MathFunction::Clamp, [sized(content.0), stretched(), sized(content.1)].into())
        }
    })
}

impl UmbruchTree<'_, '_> {
    /// Finds out which boxes have a limit that depends on the height of their content.
    pub(super) fn find_limits(&mut self) {
        // The rows of a table can need more than its `height` says, which is a least height, and flex and grid containers want
        // to know that before they lay it out. (CSS 2.1, 17.5.3)
        let has_height = |style: &taffy::Style| !style.size.height.is_auto() || !style.max_size.height.is_auto();
        let tables = self.nodes.ids().filter(|&id| {
            let node = self.node(id);
            node.content == Content::Table && node.is_item && !node.orthogonal && has_height(&node.style)
        });
        for id in tables.collect::<Vec<_>>() {
            let limits = self.node_mut(id).limits.get_or_insert_with(Default::default);
            limits.min.height.get_or_insert(SizingKeyword::MinContent);
        }
        let limited: Vec<NodeId> = self.nodes.ids().filter(|&id| self.node(id).limits.is_some()).collect();
        if limited.is_empty() {
            return;
        }
        let mut containers = vec![None; self.nodes.len()];
        for id in self.nodes.ids() {
            for child in self.nodes.children(id) {
                containers[self.nodes.slot(child)] = Some(id);
            }
        }
        for id in limited {
            let container = containers[self.nodes.slot(id)];
            let settled_by = self.settled_by(id, container);
            self.settles_heights |= settled_by == SettledBy::Container;
            if let Some(container) = container.filter(|_| settled_by == SettledBy::Container) {
                self.node_mut(container).holds_limits = true;
            }
            let limits = self.node(id).limits.as_deref();
            let fits = limits.is_some_and(|limits| [limits.min.width, limits.max.width].contains(&Some(SizingKeyword::FitContent)));
            if let Some(container) = container.filter(|_| fits) {
                self.node_mut(container).holds_fits = true;
            }
            if let Some(limits) = &mut self.node_mut(id).limits {
                limits.settled_by = settled_by;
            }
        }
    }

    fn settled_by(&self, id: NodeId, container: Option<NodeId>) -> SettledBy {
        let node = self.node(id);
        let Some(limits) = &node.limits else { return SettledBy::Nobody };
        if !of_content(limits.min.height) && !of_content(limits.max.height) {
            return SettledBy::Nobody;
        }
        let container = container.map(|container| self.node(container));
        // (a cell is as high as its content: CSS 2.1, 17.5.3)
        if container.is_some_and(|container| container.content == Content::Table) {
            return SettledBy::Nobody;
        }
        let out_of_flow = node.style.position.is_out_of_flow();
        let items = |display| matches!(display, taffy::Display::Flex | taffy::Display::Grid);
        // (so are the rows of a table: see `compute_rows_layout`)
        if node.content == Content::Table && !node.is_item {
            return SettledBy::Nobody;
        }
        if out_of_flow || container.is_some_and(|container| items(container.style.display)) {
            return SettledBy::Container;
        }
        let height = node.style.size.height;
        let given = height.is_stretch() || !(height.is_auto() || height.is_sizing_keyword());
        if given { SettledBy::Itself } else { SettledBy::Nobody }
    }

    /// Gives the boxes the lengths of the keywords that do not depend on where the box is.
    pub(super) fn resolve_limits(&mut self) {
        // (a box comes after the ones that it is in)
        let mut limited: Vec<NodeId> = self.nodes.ids().filter(|&id| self.node(id).limits.is_some()).collect();
        if limited.is_empty() {
            return;
        }
        limited.reverse();
        let measuring = std::mem::replace(&mut self.measuring_max_content, true);
        for id in limited {
            if self.node(id).style.display != taffy::Display::None {
                self.resolve_limits_of(id);
            }
        }
        self.measuring_max_content = measuring;
        let nodes: Vec<NodeId> = self.nodes.ids().collect();
        self.clear_caches(&nodes);
    }

    fn resolve_limits_of(&mut self, id: NodeId) {
        let node = self.node(id);
        let Some(limits) = node.limits.as_deref().cloned() else { return };
        let style = &node.style;
        let (box_sizing, padding, border, margin) = (style.box_sizing, style.padding, style.border, style.margin);
        // (an absolutely positioned box has the room between its insets)
        let inset = if style.position.is_out_of_flow() { style.inset } else { taffy::Rect::auto() };
        // (the height of the container of an orthogonal flow is rarely known, and nothing else limits the lines)
        let fits = if node.orthogonal { SizingKeyword::MaxContent } else { SizingKeyword::FitContent };

        let inline = [limits.min.width, limits.max.width];
        let has = |keywords: [SizingKeyword; 2]| inline.iter().flatten().any(|keyword| keywords.contains(keyword));
        let mut content = (0.0, 0.0);
        if has([SizingKeyword::MinContent, SizingKeyword::FitContent]) {
            content.0 = self.content_width(id, AvailableSpace::MinContent);
        }
        if has([SizingKeyword::MaxContent, SizingKeyword::FitContent]) {
            content.1 = self.content_width(id, AvailableSpace::MaxContent);
        }
        let edges = [padding.left, padding.right, border.left, border.right].map(|edge| edge.into_raw());
        let margins = [margin.left, margin.right, inset.left, inset.right].map(|margin| margin.into_raw());
        for (which, keyword) in [Limit::Min, Limit::Max].into_iter().zip(inline) {
            if let Some(keyword) = keyword {
                let keyword = if keyword == SizingKeyword::FitContent { fits } else { keyword };
                self.set_limit(id, which, Axis::Inline, resolve(keyword, box_sizing, &edges, &margins, content));
            }
        }

        if inline.contains(&Some(SizingKeyword::FitContent)) {
            let fits = [SizingKeyword::MinContent, SizingKeyword::MaxContent]
                .map(|keyword| resolve(keyword, box_sizing, &edges, &margins, content));
            if let Some(limits) = &mut self.node_mut(id).limits {
                limits.fits = Some(fits);
            }
        }

        // (percentages of the padding and the margins above and below are of the width, and the others of the
        // height: they are left out)
        let lengths = |edges: &[CompactLength]| -> Vec<CompactLength> {
            edges.iter().copied().filter(|edge| edge.tag() == CompactLength::LENGTH_TAG).collect()
        };
        let edges = lengths(&[padding.top, padding.bottom, border.top, border.bottom].map(|edge| edge.into_raw()));
        let mut margins = lengths(&[margin.top, margin.bottom].map(|margin| margin.into_raw()));
        margins.extend([inset.top, inset.bottom].map(|inset| inset.into_raw()));
        // The height of an image is the one of its pixels, or the one that belongs to its width. (With a percentage as
        // the width it is found out with the size: see `content_of_image`.)
        let node = self.node(id);
        let replaced = node.style.item_is_replaced;
        let natural = self.images.contains(node.entity) || self.canvases.contains(node.entity);
        let known = !(natural && node.style.size.width.into_raw().uses_percentage());
        let block = [limits.min.height, limits.max.height];
        let height = if replaced && known && block.into_iter().any(of_content) {
            let inputs = LayoutInput { axis: RequestedAxis::Both, ..probe(AvailableSpace::MaxContent) };
            self.measure_content(id, Axis::Block, inputs).height
        } else {
            0.0
        };
        for (which, keyword) in [Limit::Min, Limit::Max].into_iter().zip(block) {
            let Some(keyword) = keyword.filter(|&keyword| replaced && known || keyword == SizingKeyword::Stretch) else { continue };
            // (`fit-content` is as high as the content, too)
            let keyword = if of_content(Some(keyword)) { SizingKeyword::MaxContent } else { keyword };
            self.set_limit(id, which, Axis::Block, resolve(keyword, box_sizing, &edges, &margins, (height, height)));
        }
        if let (true, Some(limits)) = (replaced, &mut self.node_mut(id).limits) {
            limits.settled_by = SettledBy::Nobody;
        }
    }

    /// Lays out or measures a container that is as wide as its content (`lay_out`). Taffy has no width for the boxes in it
    /// that `fit-content` could refer to: it is the one that the container can have, or `min-content` or `max-content`.
    pub(super) fn with_fits(&mut self, id: NodeId, inputs: &LayoutInput, lay_out: impl FnOnce(&mut Self) -> LayoutOutput) -> LayoutOutput {
        let mut before = vec![];
        let style = self.active_style(id);
        let basis = inputs.parent_size.width;
        let edges = (style.padding.resolve_or_zero(basis, calc) + style.border.resolve_or_zero(basis, calc)).horizontal_axis_sum();
        // (as in Taffy, which gives the boxes in a container that has a width that one)
        let inherent = inputs.sizing_mode == SizingMode::InherentSize;
        if inherent && style.size.width.maybe_resolve(basis, calc).is_some() {
            return lay_out(self);
        }
        let around = if style.box_sizing == BoxSizing::ContentBox { edges } else { 0.0 };
        let limit = |limit: LengthPercentageAuto| limit.maybe_resolve(basis, calc).map(|width| width + around).filter(|_| inherent);
        let (least, most) = (limit(style.min_size.width), limit(style.max_size.width));
        for child in self.nodes.children(id).collect::<Vec<_>>() {
            let node = self.node(child);
            let Some((limits, fits)) = node.limits.as_deref().and_then(|limits| Some((limits.clone(), limits.fits?))) else { continue };
            if node.orthogonal {
                continue;
            }
            for (which, keyword) in [(Limit::Min, limits.min.width), (Limit::Max, limits.max.width)] {
                if keyword == Some(SizingKeyword::FitContent) {
                    let style = &self.node(child).style;
                    let limit = if which == Limit::Min { style.min_size.width } else { style.max_size.width };
                    let value = match inputs.available_space.width {
                        AvailableSpace::MinContent => fits[0],
                        AvailableSpace::MaxContent => fits[1],
                        AvailableSpace::Definite(width) => {
                            let room = (width.maybe_clamp(least, most) - edges).max(0.0);
                            let width = limit.maybe_resolve(Some(room), calc);
                            width.map_or(limit, LengthPercentageAuto::length)
                        }
                    };
                    self.set_limit(child, which, Axis::Inline, value);
                    before.push((child, which, limit));
                }
            }
        }
        let output = lay_out(self);
        for (child, which, limit) in before {
            self.set_limit(child, which, Axis::Inline, limit);
        }
        output
    }

    /// How narrow or how wide the content makes the border box of a box.
    fn content_width(&mut self, id: NodeId, space: AvailableSpace) -> f32 {
        self.measure_content(id, Axis::Inline, probe(space)).width
    }

    /// The size of a box that has no size and no limits in `axis`. The inputs and the size are in the axes of the box.
    fn measure_content(&mut self, id: NodeId, axis: Axis, inputs: LayoutInput) -> Size<f32> {
        let node = self.node_mut(id);
        let before = (node.style.clone(), node.window_style.clone());
        for style in std::iter::once(&mut node.style).chain(node.window_style.as_mut()) {
            *axis.of(&mut style.size) = Dimension::auto();
            *axis.of(&mut style.min_size) = LengthPercentageAuto::auto();
            *axis.of(&mut style.max_size) = LengthPercentageAuto::auto();
        }
        let caches = (std::mem::take(&mut node.cache), node.window_cache.take());
        let orthogonal = node.orthogonal;
        let inputs = if orthogonal { transpose_input(inputs) } else { inputs };
        let size = taffy::LayoutPartialTree::compute_child_layout(self, id, inputs).size;
        let node = self.node_mut(id);
        (node.style, node.window_style) = before;
        (node.cache, node.window_cache) = caches;
        if orthogonal { Size { width: size.height, height: size.width } } else { size }
    }

    /// How high the content makes the border box of a box. The inputs are in the axes of the box.
    ///
    /// `given` is the height of its content box in its style, if it has one: percentages in it are of this height, and not
    /// of the one that the content makes.
    fn content_height(&mut self, id: NodeId, inputs: &LayoutInput, given: Option<f32>) -> f32 {
        let width = inputs.known_dimensions.width.or(inputs.available_space.width.into_option());
        let widths = [width, inputs.parent_size.width];
        // (what a page cuts is not as high as the whole)
        let whole = self.node(id).window_style.is_none();
        let measured = self.node(id).limits.as_ref().and_then(|limits| limits.measured.iter().find(|&&(of, _)| of == widths));
        if let Some(&(_, height)) = measured.filter(|_| whole) {
            return height;
        }
        let inputs = LayoutInput {
            run_mode: RunMode::ComputeSize,
            sizing_mode: SizingMode::InherentSize,
            axis: RequestedAxis::Vertical,
            known_dimensions: Size { height: None, ..inputs.known_dimensions },
            known_dimensions_are_definite: Size { width: true, height: false },
            available_space: Size { height: AvailableSpace::MaxContent, ..inputs.available_space },
            ..*inputs
        };
        let height = self.with_height(id, given, |tree| tree.measure_content(id, Axis::Block, inputs).height);
        if let Some(limits) = self.node_mut(id).limits.as_mut().filter(|_| whole) {
            limits.measured.push((widths, height));
        }
        height
    }

    /// Lays out or measures a box in a block container (`lay_out`) with the limits that its content gives its height.
    pub(super) fn with_limits<T>(&mut self, id: NodeId, heights: Option<Heights>, lay_out: impl FnOnce(&mut Self) -> T) -> T {
        let Some((heights, limits)) = heights.zip(self.node(id).limits.as_deref().cloned()) else { return lay_out(self) };
        let node = self.node_mut(id);
        let before = (node.style.min_size.height, node.style.max_size.height);
        let set = |node: &mut super::tree::Node, (min, max): (LengthPercentageAuto, LengthPercentageAuto)| {
            for style in std::iter::once(&mut node.style).chain(node.window_style.as_mut()) {
                if of_content(limits.min.height) {
                    style.min_size.height = min;
                }
                if of_content(limits.max.height) {
                    style.max_size.height = max;
                }
            }
        };
        set(node, (heights.content, heights.content));
        let output = self.with_height(id, heights.percent, lay_out);
        set(self.node_mut(id), before);
        output
    }

    /// Lays out or measures a box (`lay_out`) with percentages in it that are of a height that it does not end up with.
    fn with_height<T>(&mut self, id: NodeId, height: Option<f32>, lay_out: impl FnOnce(&mut Self) -> T) -> T {
        // (the ones in a grid are of the rows)
        let Some(height) = height.filter(|_| self.node(id).style.display != taffy::Display::Grid) else { return lay_out(self) };
        let sizes = |style: &taffy::Style| (style.size.height, style.min_size.height, style.max_size.height);
        let mut before = vec![];
        for child in self.nodes.children(id).collect::<Vec<_>>() {
            let node = self.node_mut(child);
            let (size, min, max) = sizes(&node.style);
            let percent = [size.into_raw(), min.into_raw(), max.into_raw()].iter().any(|size| size.uses_percentage());
            if !percent || node.orthogonal || node.style.position.is_out_of_flow() {
                continue;
            }
            let caches = (std::mem::take(&mut node.cache), node.window_cache.take());
            before.push((child, (size, min, max), caches));
            let style = &mut node.style;
            let length = |size: LengthPercentageAuto| size.maybe_resolve(Some(height), calc).map_or(size, LengthPercentageAuto::length);
            style.size.height = size.maybe_resolve(Some(height), calc).map_or(size, Dimension::length);
            (style.min_size.height, style.max_size.height) = (length(min), length(max));
        }
        self.node_mut(id).percent_height = Some(height);
        let output = lay_out(self);
        self.node_mut(id).percent_height = None;
        for (child, sizes, caches) in before {
            let node = self.node_mut(child);
            (node.style.size.height, node.style.min_size.height, node.style.max_size.height) = sizes;
            (node.cache, node.window_cache) = caches;
            // (what is in the box is not where the layout in the cache has it)
            node.laid_out_in = None;
        }
        output
    }

    /// Gives a box the height of its content as the limits that are a keyword. Returns whether that was another one.
    fn set_height_limits(&mut self, id: NodeId, limits: &Limits, height: f32) -> bool {
        let mut changed = false;
        for (which, keyword) in [(Limit::Min, limits.min.height), (Limit::Max, limits.max.height)] {
            if of_content(keyword) {
                changed |= self.set_limit(id, which, Axis::Block, LengthPercentageAuto::length(height));
            }
        }
        changed
    }

    /// The least and the largest height of an image from its proportions (its natural size `natural`) if they are keywords
    /// and it has a width, which may be a percentage.
    pub(super) fn content_of_image(&self, id: NodeId, natural: (f32, f32), width: Option<f32>) -> (Option<f32>, Option<f32>) {
        let Some(limits) = &self.node(id).limits else { return (None, None) };
        let height = width.filter(|_| natural.0 > 0.0).map(|width| width * natural.1 / natural.0);
        let limit = |keyword| height.filter(|_| of_content(keyword));
        (limit(limits.min.height), limit(limits.max.height))
    }

    /// Changes a limit of a box, for itself and for its container. Returns whether it was another one.
    fn set_limit(&mut self, id: NodeId, which: Limit, axis: Axis, value: LengthPercentageAuto) -> bool {
        const EPSILON: f32 = 0.005;
        let node = self.node_mut(id);
        let limit = |style: &'_ mut taffy::Style, axis: Axis| match which {
            Limit::Min => std::mem::replace(axis.of(&mut style.min_size), value),
            Limit::Max => std::mem::replace(axis.of(&mut style.max_size), value),
        };
        let before = limit(&mut node.style, axis);
        // (a page that has a part of the box only may have taken its limit away)
        if let Some(style) = &mut node.window_style {
            let now = match which {
                Limit::Min => *axis.of(&mut style.min_size),
                Limit::Max => *axis.of(&mut style.max_size),
            };
            if now == before {
                limit(style, axis);
            }
        }
        if let Some(style) = &mut node.item_style {
            limit(style, axis.other());
        }
        let (before, value) = (before.into_raw(), value.into_raw());
        before.tag() != value.tag() || before.tag() != CompactLength::LENGTH_TAG || (before.value() - value.value()).abs() > EPSILON
    }

    /// Gives a box in a block container that has a height the one that its content lets it have.
    pub(super) fn limit_height(&mut self, id: NodeId, inputs: &mut LayoutInput) -> Option<Heights> {
        let node = self.node(id);
        let limits = node.limits.as_deref().filter(|limits| limits.settled_by == SettledBy::Itself)?;
        let keywords = (limits.min.height, limits.max.height);
        let orthogonal = node.orthogonal;
        let mut own = if orthogonal { transpose_input(*inputs) } else { *inputs };
        let has_width = own.known_dimensions.width.is_some() || matches!(own.available_space.width, AvailableSpace::Definite(_));
        if !has_width || (own.axis == RequestedAxis::Horizontal && own.run_mode == RunMode::ComputeSize) {
            return None;
        }
        let style = self.active_style(id);
        let basis = own.parent_size.width;
        let extras = (style.padding.resolve_or_zero(basis, calc) + style.border.resolve_or_zero(basis, calc)).vertical_axis_sum();
        let edges = if style.box_sizing == BoxSizing::ContentBox { extras } else { 0.0 };
        let around = own.parent_size.height;
        let size = style.size.height.maybe_resolve(around, calc).map(|height| height + edges);
        let height = own.known_dimensions.height.or(size)?;
        let min = style.min_size.height.maybe_resolve(around, calc).map(|height| height + edges);
        let max = style.max_size.height.maybe_resolve(around, calc).map(|height| height + edges);

        let given = (height - extras).max(0.0);
        let content = self.content_height(id, &own, Some(given));
        let min = if of_content(keywords.0) { Some(content) } else { min };
        let max = if of_content(keywords.1) { Some(content) } else { max };
        let limited = height.maybe_clamp(min, max);
        own.known_dimensions.height = Some(limited);
        *inputs = if orthogonal { transpose_input(own) } else { own };
        let percent = (limited != height).then_some(given);
        Some(Heights { percent, content: LengthPercentageAuto::length((content - edges).max(0.0)) })
    }

    /// Finds out how high the content of the boxes in a flex or grid container, or of the boxes that a box
    /// is the containing block of, is at the widths that they have. Returns whether the container has
    /// to be laid out again, because it had other limits.
    fn settle_heights(&mut self, boxes: &[NodeId], room: f32) -> bool {
        let mut changed = false;
        for &id in boxes {
            let node = self.node(id);
            let Some(limits) = node.limits.as_deref().filter(|limits| limits.settled_by == SettledBy::Container).cloned() else {
                continue;
            };
            if node.style.display == taffy::Display::None {
                continue;
            }
            let (layout, orthogonal) = (&node.layout, node.orthogonal);
            let around = (layout.padding + layout.border).sum_axes();
            let (width, edges) = if orthogonal { (layout.size.height, around.width) } else { (layout.size.width, around.height) };
            let extras = edges;
            let edges = if node.style.box_sizing == BoxSizing::ContentBox { extras } else { 0.0 };
            let size = node.style.size.height.into_raw();
            // (percentages in an item are of the height that the container gives it)
            let own = size.tag() == CompactLength::LENGTH_TAG && node.style.position.is_out_of_flow();
            let given = own.then(|| (size.value() + edges - extras).max(0.0));
            let inputs = LayoutInput {
                known_dimensions: Size { width: Some(width), height: None },
                parent_size: Size { width: Some(room).filter(|_| !orthogonal), height: None },
                ..probe(AvailableSpace::Definite(width))
            };
            let height = (self.content_height(id, &inputs, given) - edges).max(0.0);
            let other = self.set_height_limits(id, &limits, height);
            if other {
                self.node_mut(id).forget_layouts();
            }
            changed |= other;
        }
        changed
    }

    /// Lays out a flex or grid container (`lay_out`), until the limits of the boxes in it are the ones that their content gives them.
    pub(super) fn lay_out_items(&mut self, id: NodeId, inputs: LayoutInput, lay_out: impl Fn(&mut Self) -> LayoutOutput) -> LayoutOutput {
        let mut output = lay_out(self);
        if inputs.run_mode != RunMode::PerformLayout || !self.node(id).holds_limits {
            return output;
        }
        for _ in 0..MAX_PASSES {
            let style = self.active_style(id);
            let basis = inputs.parent_size.width;
            let edges = style.padding.resolve_or_zero(basis, calc) + style.border.resolve_or_zero(basis, calc);
            let room = (output.size.width - edges.horizontal_axis_sum()).max(0.0);
            let items: Vec<NodeId> =
                self.window_children(id).filter(|&item| !self.node(item).style.position.is_out_of_flow()).collect();
            if !self.settle_heights(&items, room) {
                break;
            }
            output = lay_out(self);
        }
        output
    }

    /// Lays out the out-of-flow boxes that a box is the containing block of.
    pub(super) fn lay_out_positioned(&mut self, id: NodeId, output: &mut LayoutOutput) {
        let before = self.settles_heights.then(|| output.clone());
        taffy::compute_oof_layout(self, id, output);
        let Some(before) = before else { return };
        for _ in 0..MAX_PASSES {
            let boxes = self.node(id).hoisted.clone();
            let room = before.oof_positioning_area.as_ref().map_or(before.size.width, |area| area.size.width);
            if !self.settle_heights(&boxes, room) {
                break;
            }
            *output = before.clone();
            taffy::compute_oof_layout(self, id, output);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Limit {
    Min,
    Max,
}

#[derive(Clone, Copy)]
enum Axis {
    Inline,
    Block,
}

impl Axis {
    fn of<T>(self, size: &mut Size<T>) -> &mut T {
        match self {
            Axis::Inline => &mut size.width,
            Axis::Block => &mut size.height,
        }
    }

    fn other(self) -> Axis {
        match self {
            Axis::Inline => Axis::Block,
            Axis::Block => Axis::Inline,
        }
    }
}

/// The question how wide a box is in some room.
fn probe(space: AvailableSpace) -> LayoutInput {
    LayoutInput {
        run_mode: RunMode::ComputeSize,
        sizing_mode: SizingMode::InherentSize,
        axis: RequestedAxis::Horizontal,
        known_dimensions: Size::NONE,
        known_dimensions_are_definite: Size { width: true, height: true },
        parent_size: Size::NONE,
        available_space: Size { width: space, height: AvailableSpace::MaxContent },
        vertical_margins_are_collapsible: Line::FALSE,
    }
}
