//! Tells the author about vertical text that is not on the pages. A vertical flow is not split over
//! pages: what does not fit goes over the left edge of the page (the right one for `vertical-lr`)
//! and is lost.

use rustc_hash::FxHashMap;
use specs::{Entity, ReadStorage, World, WorldExt};

use super::components::{ImageBox, LayoutEntity, TransformScopes};
use super::fragments::{Fragment, FragmentKind, FragmentTree};
use super::normal_formatting::Pages;
use super::writing_mode::Flow;
use crate::parser::ParsedData;
use crate::style::properties::computed::ComputedValues;
use crate::style::properties::specified::PositionSpec;
use crate::tree::DomRef;

/// How much of a vertical flow is on its page.
#[derive(Default)]
struct Extent {
    lines: usize,
    lost_lines: usize,
    lost_images: usize,
    /// Whether there is something of the flow on the page.
    visible: bool,
    left: bool,
    right: bool,
    /// Whether the flow is in an absolutely positioned box. One that is not on the page at all is
    /// there on purpose: it is a way to hide text.
    absolute: bool,
}

/// Logs a warning for every vertical flow that goes over the left or the right edge of its page.
pub(super) fn report(world: &World, dom: &DomRef) {
    let (Some(tree), Some(pages)) = (world.try_fetch::<FragmentTree>(), world.try_fetch::<Option<Pages>>()) else {
        return;
    };
    let Some(pages) = pages.as_ref() else { return };
    let styles = world.read_storage::<ComputedValues>();
    let images = world.read_storage::<ImageBox>();
    let scopes = world.read_resource::<TransformScopes>();
    // (in the order of the document)
    let mut found: Vec<((usize, Entity), Extent)> = vec![];
    let mut index = FxHashMap::default();
    for fragment in tree.all() {
        let is_line = matches!(fragment.kind, FragmentKind::Line);
        let is_image = !is_line && fragment.backing.is_some_and(|entity| images.get(entity).is_some());
        if !is_line && !is_image {
            continue;
        }
        let (Some(position), Some(source)) = (fragment.position, fragment.source) else { continue };
        let Some((flow, absolute)) = vertical_flow(&tree, &styles, fragment) else { continue };
        let Some(style) = styles.get(source) else { continue };
        if !style.appearance.visibility.is_visible() || is_hidden_or_moved(&scopes, source) {
            continue;
        }
        let page_width = pages.page(position.page).size.0.to_px();
        let (left, right) = (position.x.to_px(), (position.x + position.width).to_px());
        // The glyphs are in the middle of the line: the leading around them can be off the page. A
        // horizontal line can be longer than its text, so only one that is off the page counts.
        let room = if !is_line {
            0.0
        } else if Flow::from(style.text.writing_mode).is_vertical() {
            ((right - left - style.sizing.font_size.to_px()) / 2.0).max(0.0)
        } else {
            right - left
        };
        const EPSILON: f32 = 0.5;
        let over_left = left + room < -EPSILON;
        let over_right = right - room > page_width + EPSILON;
        let key = (position.page, flow);
        let at = *index.entry(key).or_insert_with(|| {
            found.push((key, Extent::default()));
            found.len() - 1
        });
        let extent = &mut found[at].1;
        let lost = over_left || over_right;
        extent.lines += is_line as usize;
        extent.lost_lines += (is_line && lost) as usize;
        extent.lost_images += (is_image && lost) as usize;
        extent.visible |= !lost;
        extent.left |= over_left;
        extent.right |= over_right;
        extent.absolute |= absolute;
    }
    for ((page, flow), extent) in found {
        if extent.lost_lines + extent.lost_images == 0 || (extent.absolute && !extent.visible) {
            continue;
        }
        let mut lost = vec![];
        if extent.lost_lines > 0 {
            lost.push(format!("{} of its {} lines", extent.lost_lines, extent.lines));
        }
        if extent.lost_images > 0 {
            lost.push(format!("{} of its images", extent.lost_images));
        }
        let edge = match (extent.left, extent.right) {
            (true, true) => "left and the right edge",
            (true, false) => "left edge",
            _ => "right edge",
        };
        let element = name_of(dom, flow).map(|name| format!(" of {name}")).unwrap_or_default();
        log::warn!(
            "page {}: the vertical text{element} goes over the {edge} of the page, where {} are cut off \
             (vertical text is not continued on the next page)",
            page + 1,
            lost.join(" and "),
        );
    }
}

/// The outermost vertical box that a fragment is in, and whether it is in an absolutely positioned
/// box.
fn vertical_flow(
    tree: &FragmentTree,
    styles: &ReadStorage<ComputedValues>,
    fragment: &Fragment,
) -> Option<(Entity, bool)> {
    let (mut flow, mut absolute) = (None, false);
    let mut current = Some(fragment);
    while let Some(fragment) = current {
        if let Some((source, style)) = fragment.source.and_then(|source| Some((source, styles.get(source)?))) {
            if Flow::from(style.text.writing_mode).is_vertical() {
                flow = Some(source);
            }
            absolute |= matches!(style.box_.position, PositionSpec::Absolute | PositionSpec::Fixed);
        }
        current = fragment.parent.map(|parent| tree.fragment(parent));
    }
    Some((flow?, absolute))
}

/// Whether what is in a box is cut off by an `overflow` on purpose, or is painted at another place
/// than the one that it has in the layout.
fn is_hidden_or_moved(scopes: &TransformScopes, entity: Entity) -> bool {
    let mut scope = scopes.scope.get(&entity);
    while let Some(info) = scope.and_then(|scope| scopes.boxes.get(scope)) {
        if info.clip.is_some() || !info.transform.0.is_empty() {
            return true;
        }
        scope = info.parent.as_ref();
    }
    false
}

/// The element of a box, as it is found in the source: its name and its `id` or its `class`.
fn name_of(node: &DomRef, entity: Entity) -> Option<String> {
    if let (ParsedData::Element(data), Some(LayoutEntity(of))) = (&node.html_data, node.layout_entity.get()) {
        if of == entity && data.pseudo_element().is_none() {
            use html5ever::{QualName, local_name, ns};
            let attributes = data.attributes.borrow();
            let attribute = [("id", local_name!("id")), ("class", local_name!("class"))]
                .into_iter()
                .find_map(|(name, local)| {
                    let value = attributes.get(&QualName::new(None, ns!(), local))?.value.trim().to_string();
                    (!value.is_empty()).then(|| format!(" {name}=\"{value}\""))
                })
                .unwrap_or_default();
            return Some(format!("<{}{attribute}>", data.name.local));
        }
    }
    crate::tree::TreeLinked::children(node).find_map(|child| name_of(&child, entity))
}
