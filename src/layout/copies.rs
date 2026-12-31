//! Copies of the boxes that are in the document more than once.
//!
//! A box has one place, and what is painted of it (its image, its text, its effects) goes by the box. So a box that is in
//! more than one place is copied, with everything in it:
//!
//! - A box with `position: fixed` is on every page, in the content area of the page (CSS Positioned Layout 3, 2.1). Pages
//!   whose content areas have the same size can share one layout of it. For every other size that a page can have, the
//!   constructed box is copied before anything is laid out ([`make`]). The pages lay out the copies that they need (see
//!   `TaffyBlockLayout`), and the others are never placed.
//! - The header and the footer rows of a table are repeated on the pages that the table goes on on. They have the
//!   layout that they have, and what the pages place are copies ([`Repetition`]), which get everything else from their
//!   originals once the pages are made ([`finish_rows`]).
//!
//! A copy is not in the document: nothing links to it, and it is not in the structure of the PDF.

use std::collections::{HashMap, HashSet};

use formel::host::{MathElement, NodeKind};
use specs::{Component, Entity, RunNow, World, WorldExt};

use super::components::{self, EntityHrefs, MathNode, MathSegment, RootNode, TextRun, TransformScopes};
use super::inline::InlineFormattingContext;
use super::mathml::MathFormat;
use super::pages::PageMargins;
use super::references::{ReferenceRun, ReferenceRuns};
use crate::ecs_hierarchy::{Hierarchy, HierarchyMut};
use crate::style::properties::computed::{ComputedValues, PixelLength};
use crate::style::properties::specified::PositionSpec;

/// The copies of the boxes with everything in them, and what they are copies of.
#[derive(Debug, Default)]
pub struct Copies(Vec<(Entity, Entity)>);

impl Copies {
    /// What the copies are copies of.
    pub fn originals(&self) -> HashMap<Entity, Entity> {
        // (the original can be a copy itself)
        let mut originals: HashMap<Entity, Entity> = HashMap::with_capacity(self.0.len());
        for (copy, original) in &self.0 {
            originals.insert(*copy, originals.get(original).copied().unwrap_or(*original));
        }
        originals
    }

    pub fn iter(&self) -> impl Iterator<Item = Entity> + '_ {
        self.0.iter().map(|(copy, _)| *copy)
    }
}

/// The copies of the fixed boxes.
#[derive(Debug, Default)]
pub struct FixedCopies {
    pub of: HashMap<Entity, Vec<Entity>>,
}

/// The header or the footer rows of a table on another page than their own.
#[derive(Debug)]
pub struct Repetition {
    /// The row group.
    pub rows: Entity,
    /// The repetition that this one is in: a table in a header row can have columns around it, and be split there.
    pub within: Option<usize>,
    /// The copies of the boxes that are placed.
    pub copies: HashMap<Entity, Entity>,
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

/// Makes `count` copies of every fixed box (that is not in another one). A copy is next to its original in the box tree.
pub(super) fn make(world: &mut World, count: usize) {
    world.insert(Copies::default());
    let mut fixed = FixedCopies::default();
    let originals = if count == 0 { vec![] } else { fixed_boxes(world) };
    for original in originals {
        let inside = boxes_in(world, original, &|_, _| false);
        for _ in 0..count {
            let map: HashMap<Entity, Entity> = inside.iter().map(|&entity| (entity, world.entities().create())).collect();
            copy(world, &inside, &map, &map);
            copy_construction(world, &inside, &map);
            HierarchyMut::fetch(world).insert_before(original, map[&original]);
            fixed.of.entry(original).or_default().push(map[&original]);
        }
    }
    world.insert(fixed);
}

/// Gives the copies of the rows that the pages have repeated what the originals have, but for their places.
pub(super) fn finish_rows(world: &mut World, rows: Vec<Repetition>) {
    // (the content of a `foreignObject` has a world of its own)
    world.entry::<Copies>().or_insert_with(Copies::default);
    let mut finished: Vec<HashMap<Entity, Entity>> = vec![];
    let mut formulas = vec![];
    for repetition in rows {
        let mut map = repetition.copies;
        let inside = {
            // (an absolutely positioned box is not repeated if its containing block is around the rows)
            let elsewhere = |entity: Entity, style: &ComputedValues| style.box_.position.is_out_of_flow() && !map.contains_key(&entity);
            boxes_in(world, repetition.rows, &elsewhere)
        };
        debug_assert!(map.keys().all(|entity| inside.contains(entity)), "what is repeated is in the rows");
        for &entity in &inside {
            map.entry(entity).or_insert_with(|| world.entities().create());
        }
        // (what refers to a box around the rows, if the rows are in ones that are repeated)
        let mut all = repetition.within.map(|within| finished[within].clone()).unwrap_or_default();
        all.extend(&map);
        copy(world, &inside, &map, &all);
        copy_layout(world, &inside, &map);
        let math = world.read_storage::<MathNode>();
        let is_formula = |entity: &&Entity| math.get(**entity).is_some_and(|node| node.kind == NodeKind::Math(MathElement::Math));
        formulas.extend(inside.iter().filter(is_formula).map(|entity| map[entity]));
        finished.push(all);
    }
    if !formulas.is_empty() {
        MathFormat { only: Some(formulas) }.run_now(world);
    }
}

/// Adds the texts of the copies that are copies of texts of `references` to them.
pub(super) fn copy_references(world: &World, references: &mut ReferenceRuns) {
    let runs: HashMap<Entity, usize> = references.runs.iter().enumerate().map(|(index, run)| (run.run, index)).collect();
    for (copy, original) in &world.read_resource::<Copies>().0 {
        if let Some(&index) = runs.get(original) {
            let run = ReferenceRun { run: *copy, ..references.runs[index].clone() };
            references.runs.push(run);
        }
    }
}

/// Gives the copies the links of their originals.
pub(super) fn copy_links(world: &World) {
    let copies = world.read_resource::<Copies>();
    let mut hrefs = world.write_resource::<EntityHrefs>();
    for (copy, original) in &copies.0 {
        if let Some(href) = hrefs.0.get(&original.id()).cloned() {
            hrefs.0.insert(copy.id(), href);
        }
    }
    world.write_resource::<crate::tagging::StructureTree>().copy_links(&copies.0);
}

/// The fixed boxes of the document, without the ones in another one.
fn fixed_boxes(world: &World) -> Vec<Entity> {
    let RootNode(root) = *world.read_resource::<RootNode>();
    let found = std::cell::RefCell::new(vec![]);
    if let Some(root) = root {
        boxes_in(world, root, &|entity, style| {
            let is_fixed = style.box_.position == PositionSpec::Fixed;
            if is_fixed {
                found.borrow_mut().push(entity);
            }
            is_fixed
        });
    }
    let hierarchy = Hierarchy::fetch(world);
    found.into_inner().into_iter().filter(|&entity| hierarchy.child(entity).is_some()).collect()
}

/// A box and everything in it, except for the boxes that `without` accepts, and what is in them.
fn boxes_in(world: &World, entity: Entity, without: &dyn Fn(Entity, &ComputedValues) -> bool) -> Vec<Entity> {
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
        if styles.get(entity).is_some_and(|style| without(entity, style)) {
            continue;
        }
        found.push(entity);
        pending.extend(hierarchy.children(entity));
        pending.extend(paragraphs.get(entity).iter().flat_map(|paragraph| &paragraph.elements));
        pending.extend(math.get(entity).iter().flat_map(|node| node.child_entities()));
    }
    found
}

/// Copies a component of the entities `inside` to the ones that `map` has for them, if they have none.
fn components<C: Component + Clone>(world: &World, inside: &[Entity], map: &HashMap<Entity, Entity>, change: impl Fn(&mut C)) {
    let mut storage = world.write_storage::<C>();
    for entity in inside {
        let copy = map[entity];
        if storage.contains(copy) {
            continue;
        }
        if let Some(mut component) = storage.get(*entity).cloned() {
            change(&mut component);
            storage.insert(copy, component).expect("the entity was created");
        }
    }
}

fn moved(map: &HashMap<Entity, Entity>, entity: &mut Entity) {
    *entity = map.get(entity).copied().unwrap_or(*entity);
}

/// Makes the entities of `map` copies of the ones of `inside`: what they are, and the effects on them. `all` are the copies
/// of the boxes around them, too.
fn copy(world: &World, inside: &[Entity], map: &HashMap<Entity, Entity>, all: &HashMap<Entity, Entity>) {
    components::<ComputedValues>(world, inside, map, |_| {});
    components::<TextRun>(world, inside, map, |_| {});
    components::<components::RelativeOffset>(world, inside, map, |_| {});
    components::<components::VerticalAlignment>(world, inside, map, |_| {});
    components::<components::ListMarker>(world, inside, map, |_| {});
    components::<components::ImageBox>(world, inside, map, |_| {});
    components::<MathNode>(world, inside, map, |node| {
        node.children.iter_mut().for_each(|child| moved(map, child));
        for segment in node.segments.iter_mut().flatten() {
            if let MathSegment::Foreign(entity) = segment {
                moved(map, entity);
            }
        }
    });

    let mut scopes = world.write_resource::<TransformScopes>();
    for entity in inside {
        if let Some(mut scope) = scopes.scope.get(entity).copied() {
            moved(all, &mut scope);
            scopes.scope.insert(map[entity], scope);
        }
        if let Some(mut scope) = scopes.boxes.get(entity).cloned() {
            scope.parent.iter_mut().for_each(|parent| moved(all, parent));
            scopes.boxes.insert(map[entity], scope);
        }
        if scopes.escaped.contains(entity) {
            scopes.escaped.insert(map[entity]);
        }
    }
    world.write_resource::<Copies>().0.extend(inside.iter().map(|entity| (map[entity], *entity)));
}

/// Copies what the layout of the boxes needs.
fn copy_construction(world: &World, inside: &[Entity], map: &HashMap<Entity, Entity>) {
    components::<components::ElementAlign>(world, inside, map, |_| {});
    components::<components::CanvasSize>(world, inside, map, |_| {});
    components::<components::TableCellSpan>(world, inside, map, |_| {});
    components::<components::TableColumns>(world, inside, map, |_| {});
    components::<components::StaticAnchor>(world, inside, map, |anchor| moved(map, &mut anchor.0));
    components::<components::LabelledControl>(world, inside, map, |_| {});
    components::<InlineFormattingContext>(world, inside, map, |paragraph| paragraph.elements.iter_mut().for_each(|entity| moved(map, entity)));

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
}

/// Copies what the layout has made of the boxes. The paragraphs that are on the page are copied already, with the lines
/// that it has.
fn copy_layout(world: &World, inside: &[Entity], map: &HashMap<Entity, Entity>) {
    components::<components::IntrinsicSize>(world, inside, map, |_| {});
    components::<components::Decoration>(world, inside, map, |_| {});
    let mut paragraphs = world.write_storage::<InlineFormattingContext>();
    for entity in inside {
        if let Some(paragraph) = paragraphs.get_mut(map[entity]) {
            paragraph.elements.iter_mut().for_each(|entity| moved(map, entity));
            paragraph.atom_offsets.iter_mut().for_each(|(entity, _)| moved(map, entity));
        }
    }
}
