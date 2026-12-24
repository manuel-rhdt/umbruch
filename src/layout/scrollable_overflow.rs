//! The scrollable overflow area of the boxes with an `overflow`: how large their content is, for
//! `background-attachment: local`. Nothing scrolls on a page, but the area still decides where such
//! a background is.
//! https://www.w3.org/TR/css-overflow-3/#scrollable

use rustc_hash::FxHashMap;
use specs::{Entity, ReadStorage, World, WorldExt};

use super::components::{Decoration, Position, TransformScopes};
use super::fragments::{FragmentId, FragmentKind, FragmentTree};
use super::inline::LineOverflow;
use super::writing_mode::Flow;
use crate::display_list::Rect;
use crate::style::properties::computed::{ComputedValues, PixelLength};
use crate::style::properties::specified::{BackgroundAttachment, Direction, Overflow, PositionSpec};
use crate::style::properties::transform::Matrix;

/// Whether the box is a scroll container: `overflow: clip` cuts off its content too, but there is
/// nothing to scroll.
fn is_scroll_container(style: &ComputedValues) -> bool {
    let (x, y) = style.box_.overflow();
    [x, y].into_iter().any(|overflow| !matches!(overflow, Overflow::Visible | Overflow::Clip))
}

/// The scrollable overflow area, at the place where it is before anything is scrolled, of every
/// scroll container that has a `background-attachment: local`, by the entity of its decoration.
pub(crate) fn local_background_areas(world: &World) -> FxHashMap<Entity, Rect> {
    let mut areas = FxHashMap::default();
    let Some(tree) = world.try_fetch::<FragmentTree>() else { return areas };
    let measure = Measure {
        tree: &tree,
        styles: world.read_storage(),
        decorations: world.read_storage(),
        scopes: &world.read_resource::<TransformScopes>(),
        lines: world.try_fetch::<LineOverflow>().map(|lines| lines.0.clone()).unwrap_or_default(),
    };
    for (id, fragment) in tree.all().iter().enumerate() {
        let (Some(entity), Some(source)) = (fragment.decoration, fragment.source) else { continue };
        let Some(style) = measure.styles.get(source) else { continue };
        let local = style.background.background_attachment.contains(&BackgroundAttachment::Local);
        // (a box that the engine does not clip, like the root, is not a scroll container)
        let clips = measure.scopes.boxes.get(&source).is_some_and(|scope| scope.clip.is_some());
        if local && clips && is_scroll_container(style) {
            if let Some(area) = measure.scrollable(id, entity, style) {
                areas.insert(entity, area);
            }
        }
    }
    areas
}

struct Measure<'a, 'w> {
    tree: &'a FragmentTree,
    styles: ReadStorage<'w, ComputedValues>,
    decorations: ReadStorage<'w, Decoration>,
    scopes: &'a TransformScopes,
    /// The lines whose content is longer than they are.
    lines: FxHashMap<Entity, Rect>,
}

impl Measure<'_, '_> {
    fn scrollable(&self, id: FragmentId, entity: Entity, style: &ComputedValues) -> Option<Rect> {
        let position = self.tree.fragment(id).position?;
        let decoration = self.decorations.get(entity)?;
        let content = rect(&position);
        let padding_box = outset(content, decoration.padding);
        let mut in_flow = content;
        let mut area = padding_box;
        for child in self.children(id) {
            if let Some(overflow) = self.overflow(child) {
                area = area.union(overflow);
            }
            if let Some(margin_box) = self.in_flow(child) {
                in_flow = in_flow.union(margin_box);
            }
        }
        // the content keeps its distance to the edges of the box at the end of the scrolling
        area = area.union(outset(in_flow, decoration.padding));

        // What is in front of the start edges cannot be scrolled to.
        let (rtl, flow) = (style.text.direction == Direction::Rtl, Flow::from(style.text.writing_mode));
        let from_right = flow == Flow::VerticalRl || (rtl && !flow.is_vertical());
        let from_bottom = rtl && flow.is_vertical();
        let (x0, x1) = if from_right { (area.x, padding_box.xmax()) } else { (padding_box.x, area.xmax()) };
        let (y0, y1) = if from_bottom { (area.y, padding_box.ymax()) } else { (padding_box.y, area.ymax()) };
        Some(Rect { x: x0, y: y0, width: x1 - x0, height: y1 - y0 })
    }

    /// What is directly in a fragment. The columns of a multi-column container are not boxes, so
    /// what is in them counts as in the container.
    fn children(&self, id: FragmentId) -> Vec<FragmentId> {
        let mut found = Vec::new();
        for &child in self.tree.children(id) {
            match self.tree.fragment(child).kind {
                FragmentKind::Column(_) => found.extend(self.children(child)),
                _ => found.push(child),
            }
        }
        found
    }

    /// The margin box of a child that is in the flow of the box, or the content of a line.
    fn in_flow(&self, id: FragmentId) -> Option<Rect> {
        let fragment = self.tree.fragment(id);
        let position = fragment.position?;
        match fragment.kind {
            FragmentKind::Line => Some(self.line(id, &position)),
            FragmentKind::Box { .. } => {
                let absolute = fragment
                    .source
                    .and_then(|source| self.styles.get(source))
                    .is_some_and(|style| matches!(style.box_.position, PositionSpec::Absolute | PositionSpec::Fixed));
                if absolute {
                    return None;
                }
                let decoration = fragment.backing.and_then(|entity| self.decorations.get(entity));
                Some(match decoration {
                    Some(decoration) => {
                        outset(outset(outset(rect(&position), decoration.padding), decoration.border), decoration.margin)
                    }
                    None => rect(&position),
                })
            }
            _ => None,
        }
    }

    fn line(&self, id: FragmentId, position: &Position) -> Rect {
        let long = self.tree.fragment(id).backing.and_then(|entity| self.lines.get(&entity));
        long.map_or(rect(position), |content| rect(position).union(*content))
    }

    /// The area that a fragment and what is in it cover, as far as it is not cut off.
    fn overflow(&self, id: FragmentId) -> Option<Rect> {
        let fragment = self.tree.fragment(id);
        let position = fragment.position?;
        if matches!(fragment.kind, FragmentKind::Line) {
            return self.with_children(id, self.line(id, &position), None);
        }
        // (a paragraph is in its lines, whose boxes are the ones that count)
        if !matches!(fragment.kind, FragmentKind::Box { .. } | FragmentKind::InlineBox | FragmentKind::Embedded) {
            return None;
        }
        let decoration = fragment.backing.and_then(|entity| self.decorations.get(entity));
        let padding_box = decoration.map_or(rect(&position), |deco| outset(rect(&position), deco.padding));
        let border_box = decoration.map_or(padding_box, |deco| outset(padding_box, deco.border));
        let scope = fragment.source.and_then(|source| self.scopes.boxes.get(&source));
        let clip = scope.and_then(|scope| scope.clip).map(|clip| (clip.x, clip.y, padding_box));
        let area = self.with_children(id, border_box, clip)?;
        let matrix = scope.and_then(|scope| {
            scope.transform.matrix(
                &scope.origin,
                position.x.to_px(),
                position.y.to_px(),
                position.width.to_px(),
                position.height.to_px(),
                scope.font_size,
            )
        });
        Some(matrix.map_or(area, |matrix| transformed(area, matrix)))
    }

    fn with_children(&self, id: FragmentId, own: Rect, clip: Option<(bool, bool, Rect)>) -> Option<Rect> {
        let mut area = own;
        for child in self.children(id) {
            let Some(mut part) = self.overflow(child) else { continue };
            if let Some((x, y, to)) = clip {
                let zero = PixelLength(0.0);
                if x {
                    let (start, end) = (part.x.max(to.x), part.xmax().min(to.xmax()));
                    (part.x, part.width) = (start.min(to.xmax()), (end - start).max(zero));
                }
                if y {
                    let (start, end) = (part.y.max(to.y), part.ymax().min(to.ymax()));
                    (part.y, part.height) = (start.min(to.ymax()), (end - start).max(zero));
                }
            }
            area = area.union(part);
        }
        Some(area)
    }
}

fn rect(position: &Position) -> Rect {
    Rect { x: position.x, y: position.y, width: position.width, height: position.height }
}

fn outset(rect: Rect, by: super::components::EdgeValues<PixelLength>) -> Rect {
    Rect {
        x: rect.x - by.left,
        y: rect.y - by.top,
        width: rect.width + by.left + by.right,
        height: rect.height + by.top + by.bottom,
    }
}

/// The bounding box of a transformed rectangle.
fn transformed(rect: Rect, [a, b, c, d, e, f]: Matrix) -> Rect {
    let (x0, y0, x1, y1) = (rect.x.to_px(), rect.y.to_px(), rect.xmax().to_px(), rect.ymax().to_px());
    let corners = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(|(x, y)| (a * x + c * y + e, b * x + d * y + f));
    let bounds = |values: [f32; 4]| {
        (values.into_iter().fold(f32::INFINITY, f32::min), values.into_iter().fold(f32::NEG_INFINITY, f32::max))
    };
    let (left, right) = bounds(corners.map(|(x, _)| x));
    let (top, bottom) = bounds(corners.map(|(_, y)| y));
    Rect {
        x: PixelLength(left),
        y: PixelLength(top),
        width: PixelLength(right - left),
        height: PixelLength(bottom - top),
    }
}
