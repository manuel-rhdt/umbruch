//! Copies of the boxes with `position: fixed`, for the pages that need another layout of them.
//!
//! A fixed box is on every page, in the content area of the page (CSS Positioned Layout 3, 2.1). Pages whose content
//! areas have the same size can share one layout of it. For every other size that a page can have, the constructed box is
//! copied here, with everything in it, before anything is laid out. The pages lay out the copies that they need (see
//! `TaffyBlockLayout`), and the others are never placed.
//!
//! A copy is next to its original in the box tree. It is not in the document: nothing links to it, and it is not in the
//! structure of the PDF.

use std::collections::{HashMap, HashSet};

use specs::{Component, Entity, World, WorldExt};

use super::components::{self, EntityHrefs, MathNode, MathSegment, RootNode, TextRun, TransformScopes};
use super::inline::InlineFormattingContext;
use super::pages::PageMargins;
use super::references::{ReferenceRun, ReferenceRuns};
use crate::ecs_hierarchy::{Hierarchy, HierarchyMut};
use crate::style::properties::computed::{ComputedValues, PixelLength};
use crate::style::properties::specified::PositionSpec;

#[derive(Debug, Default, Clone)]
pub struct FixedCopies {
    /// The copies of the fixed boxes.
    pub of: HashMap<Entity, Vec<Entity>>,
    /// The copies of the boxes with everything in them, and what they are copies of.
    originals: Vec<(Entity, Entity)>,
}

/// How many sizes the content areas of the pages can have.
pub(super) fn area_sizes(margins: &PageMargins, size: (PixelLength, PixelLength)) -> usize {
    let mut sizes: Vec<(PixelLength, PixelLength)> = vec![];
    let kinds = margins.pages.iter().map(|(page, edges)| (*edges, margins.sizes.get(page).copied().unwrap_or(size)));
    for (edges, size) in kinds.chain(margins.pages.is_empty().then_some((margins.base, size))) {
        let area = (size.0 - edges.left - edges.right, size.1 - edges.top - edges.bottom);
        if !sizes.contains(&area) {
            sizes.push(area);
        }
    }
    sizes.len()
}

/// Makes `count` copies of every fixed box (that is not in another one). The texts in them that `references` made are
/// texts of the references, too.
pub(super) fn make(world: &mut World, count: usize, references: &mut ReferenceRuns) {
    let mut copies = FixedCopies::default();
    let originals = if count == 0 { vec![] } else { fixed_boxes(world) };
    for original in originals {
        let inside = boxes_in(world, original, false);
        for _ in 0..count {
            let map: HashMap<Entity, Entity> = inside.iter().map(|&entity| (entity, world.entities().create())).collect();
            copy(world, &inside, &map);
            HierarchyMut::fetch(world).insert_before(original, map[&original]);
            copies.of.entry(original).or_default().push(map[&original]);
            let copied = references.runs.iter().filter_map(|run| Some(ReferenceRun { run: *map.get(&run.run)?, ..run.clone() }));
            let copied: Vec<_> = copied.collect();
            references.runs.extend(copied);
            copies.originals.extend(inside.iter().map(|&entity| (map[&entity], entity)));
        }
    }
    world.insert(copies);
    copy_links(world);
}

/// Gives the copies the links of their originals.
pub(super) fn copy_links(world: &World) {
    let copies = world.read_resource::<FixedCopies>();
    let mut hrefs = world.write_resource::<EntityHrefs>();
    for &(copy, original) in &copies.originals {
        if let Some(href) = hrefs.0.get(&original.id()).cloned() {
            hrefs.0.insert(copy.id(), href);
        }
    }
    world.write_resource::<crate::tagging::StructureTree>().copy_links(&copies.originals);
}

/// The fixed boxes of the document, without the ones in another one.
fn fixed_boxes(world: &World) -> Vec<Entity> {
    let RootNode(root) = *world.read_resource::<RootNode>();
    let styles = world.read_storage::<ComputedValues>();
    let is_fixed = |entity: Entity| styles.get(entity).is_some_and(|style| style.box_.position == PositionSpec::Fixed);
    let boxes = root.map_or(vec![], |root| boxes_in(world, root, true));
    let hierarchy = Hierarchy::fetch(world);
    boxes.into_iter().filter(|&entity| is_fixed(entity) && hierarchy.child(entity).is_some()).collect()
}

/// A box and everything in it, except for what is in the fixed boxes in it if `around_fixed`.
fn boxes_in(world: &World, entity: Entity, around_fixed: bool) -> Vec<Entity> {
    let styles = world.read_storage::<ComputedValues>();
    let hierarchy = Hierarchy::fetch(world);
    let paragraphs = world.read_storage::<InlineFormattingContext>();
    let math = world.read_storage::<MathNode>();
    let mut found = vec![];
    let mut seen = HashSet::new();
    let mut pending = vec![entity];
    while let Some(entity) = pending.pop() {
        if !seen.insert(entity) {
            continue;
        }
        found.push(entity);
        if around_fixed && styles.get(entity).is_some_and(|style| style.box_.position == PositionSpec::Fixed) {
            continue;
        }
        pending.extend(hierarchy.children(entity));
        pending.extend(paragraphs.get(entity).iter().flat_map(|paragraph| &paragraph.elements));
        pending.extend(math.get(entity).iter().flat_map(|node| node.child_entities()));
    }
    found
}

/// Gives the entities of `map` what the construction gave the ones of `inside`, which they are copies of.
fn copy(world: &World, inside: &[Entity], map: &HashMap<Entity, Entity>) {
    fn components<C: Component + Clone>(world: &World, inside: &[Entity], map: &HashMap<Entity, Entity>, change: impl Fn(&mut C)) {
        let mut storage = world.write_storage::<C>();
        for entity in inside {
            if let Some(mut component) = storage.get(*entity).cloned() {
                change(&mut component);
                storage.insert(map[entity], component).expect("the entity was created");
            }
        }
    }
    let moved = |entity: &mut Entity| *entity = map.get(entity).copied().unwrap_or(*entity);

    components::<ComputedValues>(world, inside, map, |_| {});
    components::<TextRun>(world, inside, map, |_| {});
    components::<components::RelativeOffset>(world, inside, map, |_| {});
    components::<components::ElementAlign>(world, inside, map, |_| {});
    components::<components::VerticalAlignment>(world, inside, map, |_| {});
    components::<components::CanvasSize>(world, inside, map, |_| {});
    components::<components::ListMarker>(world, inside, map, |_| {});
    components::<components::ImageBox>(world, inside, map, |_| {});
    components::<components::TableCellSpan>(world, inside, map, |_| {});
    components::<components::TableColumns>(world, inside, map, |_| {});
    components::<components::StaticAnchor>(world, inside, map, |anchor| moved(&mut anchor.0));
    components::<InlineFormattingContext>(world, inside, map, |paragraph| paragraph.elements.iter_mut().for_each(moved));
    components::<MathNode>(world, inside, map, |node| {
        node.children.iter_mut().for_each(moved);
        for segment in node.segments.iter_mut().flatten() {
            if let MathSegment::Foreign(entity) = segment {
                moved(entity);
            }
        }
    });

    let mut hierarchy = HierarchyMut::fetch(world);
    for entity in inside {
        let children: Vec<Entity> = hierarchy.children(*entity).collect();
        if hierarchy.parent(*entity).is_some() {
            hierarchy.ensure_parent(map[entity]);
        }
        for child in children {
            hierarchy.append_child(map[entity], map[&child]);
        }
    }

    let mut scopes = world.write_resource::<TransformScopes>();
    for entity in inside {
        if let Some(mut scope) = scopes.scope.get(entity).copied() {
            moved(&mut scope);
            scopes.scope.insert(map[entity], scope);
        }
        if let Some(mut scope) = scopes.boxes.get(entity).cloned() {
            scope.parent.iter_mut().for_each(moved);
            scopes.boxes.insert(map[entity], scope);
        }
        if scopes.escaped.contains(entity) {
            scopes.escaped.insert(map[entity]);
        }
    }
}
