//! Experimental page-local paint plans built from the ordered layout flow.
//!
//! Only in-flow decorations, images, anchored paragraphs and inline graphics are planned. Existing transform and
//! opacity scopes are nested, but this is not a complete CSS stacking implementation. Unplanned
//! entities are reported. Rendering uses this plan for ordinary block flow when it covers
//! every emitted paint item.

use std::collections::{HashMap, HashSet};

use specs::{Entity, Join, World, WorldExt};

use super::components::{
    BlockLevelElement, Decoration, DecorationFragment, ExtraPaintFlow, Fragmented, ImageBox,
    PaintGraphics, PaintMarginBoxes, PaintParagraph, PaintParagraphs, Paragraph, Position,
    TextList, TransformScopes, VectorGraphics,
};
use super::normal_formatting::Pages;

/// References existing components; no graphics commands or text are copied into the plan.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum PaintEntry {
    /// Page style and propagated canvas background, when present.
    PageBackground,
    CanvasBackground,
    Decoration {
        entity: Entity,
        owner: Entity,
    },
    /// The borders of a part of a table with collapsing borders, which are in front of what the
    /// table contains that is painted with the backgrounds.
    CollapsedBorders(Entity),
    Image(Entity),
    Paragraph(Entity),
    VectorGraphics(Entity),
    BeginScope(Entity),
    EndScope(Entity),
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum PaintKind {
    Decoration,
    CollapsedBorders,
    Image,
    Paragraph,
    VectorGraphics,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Unplanned {
    pub entity: Entity,
    pub kind: PaintKind,
}

#[derive(Debug, Default)]
pub struct PagePlan {
    pub entries: Vec<PaintEntry>,
    pub unplanned: Vec<Unplanned>,
}

#[derive(Debug, Default)]
pub struct PaintPlan {
    pub pages: Vec<PagePlan>,
}

// Temporary arena of context edges and paint entries. Sorting the arena by parent and phase
// produces contiguous child ranges without a separately allocated vector for every context.
#[derive(Debug, Copy, Clone)]
enum Item {
    Paint(PaintEntry),
    Context(usize),
}
#[derive(Debug, Copy, Clone)]
struct OrderedItem {
    parent: usize,
    phase: u8,
    order: usize,
    item: Item,
}

struct PageBuilder {
    contexts: HashMap<Entity, usize>,
    owners: Vec<Option<Entity>>,
    items: Vec<OrderedItem>,
    planned: HashSet<(PaintKind, Entity)>,
}

impl PageBuilder {
    fn new() -> Self {
        Self {
            contexts: HashMap::new(),
            owners: vec![None],
            items: vec![],
            planned: HashSet::new(),
        }
    }

    fn context(&mut self, scope: Option<Entity>, order: usize, scopes: &TransformScopes) -> usize {
        let Some(owner) = scope else { return 0 };
        if let Some(&id) = self.contexts.get(&owner) {
            return id;
        }
        let Some(info) = scopes.boxes.get(&owner) else {
            return 0;
        };
        let parent = self.context(info.parent, order, scopes);
        let id = self.owners.len();
        self.owners.push(Some(owner));
        self.contexts.insert(owner, id);
        // Supported transformed/opacity contexts are atomic and follow ordinary in-flow content.
        // This is a limited phase model, not CSS z-index or complete stacking semantics.
        self.items.push(OrderedItem {
            parent,
            phase: 2,
            order,
            item: Item::Context(id),
        });
        id
    }

    fn push(
        &mut self,
        entity: Entity,
        owner: Entity,
        kind: PaintKind,
        order: usize,
        scopes: &TransformScopes,
    ) {
        if !self.planned.insert((kind, entity)) {
            return;
        }
        let parent = self.context(scopes.scope.get(&owner).copied(), order, scopes);
        let (phase, entry) = match kind {
            PaintKind::Decoration => (0, PaintEntry::Decoration { entity, owner }),
            PaintKind::CollapsedBorders => (0, PaintEntry::CollapsedBorders(entity)),
            PaintKind::Image => (1, PaintEntry::Image(entity)),
            PaintKind::Paragraph => (1, PaintEntry::Paragraph(entity)),
            PaintKind::VectorGraphics => (1, PaintEntry::VectorGraphics(entity)),
        };
        self.items.push(OrderedItem {
            parent,
            phase,
            order,
            item: Item::Paint(entry),
        });
    }

    fn finish(mut self, unplanned: Vec<Unplanned>) -> PagePlan {
        self.items
            .sort_by_key(|item| (item.parent, item.phase, item.order));
        let mut ranges = vec![0..0; self.owners.len()];
        for (index, item) in self.items.iter().enumerate() {
            let range = &mut ranges[item.parent];
            if range.is_empty() {
                range.start = index;
            }
            range.end = index + 1;
        }
        // Iterative traversal keeps each known scope contiguous without recursion.
        let mut entries = Vec::with_capacity(self.items.len() + 2);
        entries.push(PaintEntry::PageBackground);
        entries.push(PaintEntry::CanvasBackground);
        let mut stack = vec![(0usize, ranges[0].start)];
        while let Some((context, next)) = stack.last_mut() {
            if *next == ranges[*context].end {
                let context = *context;
                stack.pop();
                if let Some(owner) = self.owners[context] {
                    entries.push(PaintEntry::EndScope(owner));
                }
                continue;
            }
            let item = self.items[*next].item;
            *next += 1;
            match item {
                Item::Paint(entry) => entries.push(entry),
                Item::Context(child) => {
                    entries.push(PaintEntry::BeginScope(self.owners[child].unwrap()));
                    stack.push((child, ranges[child].start));
                }
            }
        }
        PagePlan { entries, unplanned }
    }
}

/// Build page plans by walking TextList directly. PDF tags stay with the referenced content.
pub fn build(world: &World) -> PaintPlan {
    let text_list = world.read_resource::<TextList>();
    let positions = world.read_storage::<Position>();
    let decorations = world.read_storage::<Decoration>();
    let fragments = world.read_storage::<DecorationFragment>();
    let fragmented = world.read_storage::<Fragmented>();
    let paragraphs = world.read_storage::<Paragraph>();
    let images = world.read_storage::<ImageBox>();
    let graphics = world.read_storage::<VectorGraphics>();
    let entities = world.entities();
    let scopes = world.read_resource::<TransformScopes>();
    let pages = world.read_resource::<Option<Pages>>();
    let mut builders: Vec<_> = (0..pages.as_ref().map_or(0, Pages::num_pages))
        .map(|_| PageBuilder::new())
        .collect();

    // These flat indices group associations by source without one Vec allocation per source.
    let mut parts: Vec<_> = (&entities, &fragments, &positions)
        .join()
        .map(|(entity, fragment, pos)| (fragment.0.id(), pos.page, entity))
        .collect();
    parts.sort_by_key(|&(source, page, _)| (source, page));
    let mut text: Vec<PaintParagraph> = world
        .try_fetch::<PaintParagraphs>()
        .map_or_else(Vec::new, |records| records.0.clone());
    text.sort_by_key(|record| (record.first_line.id(), !record.marker));
    let mut inline_graphics = world
        .try_fetch::<PaintGraphics>()
        .map_or_else(Vec::new, |records| records.0.clone());
    inline_graphics.sort_by_key(|record| record.line.id());

    let extras = world.try_fetch::<ExtraPaintFlow>();
    let extra = extras.as_deref().map_or(&[][..], |flow| flow.0.as_slice());
    let mut extra_index = 0;
    // Merge suppressed layout events at their recorded insertion positions without copying
    // TextList. These establish coverage only, not final CSS stacking order.
    let mut order = 0;
    for index in 0..=text_list.list.len() {
        while extra_index < extra.len() && extra[extra_index].before == index {
            let item = extra[extra_index].element;
            extra_index += 1;
            plan_item(
                item,
                order,
                &mut builders,
                &parts,
                &text,
                &inline_graphics,
                &fragmented,
                &decorations,
                &positions,
                &images,
                &scopes,
            );
            order += 1;
        }
        if let Some(&item) = text_list.list.get(index) {
            plan_item(
                item,
                order,
                &mut builders,
                &parts,
                &text,
                &inline_graphics,
                &fragmented,
                &decorations,
                &positions,
                &images,
                &scopes,
            );
            order += 1;
        }
    }

    if let Some(margins) = world.try_fetch::<PaintMarginBoxes>() {
        for (index, margin) in margins.0.iter().enumerate() {
            if let Some(builder) = builders.get_mut(margin.page) {
                let items = [
                    margin.decoration.map(|entity| (
                        PaintKind::Decoration, entity, PaintEntry::Decoration { entity, owner: entity },
                    )),
                    margin.paragraph.map(|entity| (PaintKind::Paragraph, entity, PaintEntry::Paragraph(entity))),
                    margin.text_decoration.map(|entity| (
                        PaintKind::VectorGraphics, entity, PaintEntry::VectorGraphics(entity),
                    )),
                ];
                for (offset, item) in items.into_iter().enumerate() {
                    if let Some((kind, entity, entry)) = item {
                        builder.planned.insert((kind, entity));
                        builder.items.push(OrderedItem {
                            parent: 0,
                            phase: 3,
                            order: index * 3 + offset,
                            item: Item::Paint(entry),
                        });
                    }
                }
            }
        }
    }

    let mut missing: Vec<Vec<Unplanned>> = (0..builders.len()).map(|_| Vec::new()).collect();
    let mut report = |entity: Entity, pos: &Position, kind: PaintKind| {
        if let (Some(builder), Some(unplanned)) =
            (builders.get(pos.page), missing.get_mut(pos.page))
        {
            if !builder.planned.contains(&(kind, entity)) {
                unplanned.push(Unplanned { entity, kind });
            }
        }
    };
    for (entity, pos, _, ()) in (&entities, &positions, &decorations, !&fragmented).join() {
        report(entity, pos, PaintKind::Decoration);
    }
    for (entity, pos, _) in (&entities, &positions, &paragraphs).join() {
        report(entity, pos, PaintKind::Paragraph);
    }
    for (entity, pos, _) in (&entities, &positions, &images).join() {
        report(entity, pos, PaintKind::Image);
    }
    for (entity, pos, _) in (&entities, &positions, &graphics).join() {
        report(entity, pos, PaintKind::VectorGraphics);
    }
    PaintPlan {
        pages: builders
            .into_iter()
            .zip(missing)
            .map(|(b, u)| b.finish(u))
            .collect(),
    }
}

#[allow(clippy::too_many_arguments)]
fn plan_item(
    item: BlockLevelElement,
    order: usize,
    builders: &mut [PageBuilder],
    parts: &[(u32, usize, Entity)],
    text: &[PaintParagraph],
    inline_graphics: &[super::components::PaintGraphic],
    fragmented: &specs::ReadStorage<'_, Fragmented>,
    decorations: &specs::ReadStorage<'_, Decoration>,
    positions: &specs::ReadStorage<'_, Position>,
    images: &specs::ReadStorage<'_, ImageBox>,
    scopes: &TransformScopes,
) {
    match item {
        BlockLevelElement::ContainerStart(owner) if fragmented.get(owner).is_some() => {
            let start = parts.partition_point(|(source, _, _)| *source < owner.id());
            let end = parts.partition_point(|(source, _, _)| *source <= owner.id());
            let mut i = start;
            while i < end {
                let page = parts[i].1;
                let mut j = i + 1;
                while j < end && parts[j].1 == page {
                    j += 1;
                }
                // Multiple fragments on one page have no retained relative order here.
                if j == i + 1 {
                    if let Some(builder) = builders.get_mut(page) {
                        builder.push(parts[i].2, owner, PaintKind::Decoration, order, scopes);
                    }
                }
                i = j;
            }
        }
        BlockLevelElement::ContainerStart(owner) if decorations.get(owner).is_some() => {
            if let Some(pos) = positions.get(owner) {
                if let Some(builder) = builders.get_mut(pos.page) {
                    builder.push(owner, owner, PaintKind::Decoration, order, scopes);
                }
            }
        }
        BlockLevelElement::Leaf(line) => {
            if images.get(line).is_some() {
                if let Some(pos) = positions.get(line) {
                    if let Some(builder) = builders.get_mut(pos.page) {
                        builder.push(line, line, PaintKind::Image, order, scopes);
                    }
                }
            }
            let start = inline_graphics.partition_point(|record| record.line.id() < line.id());
            let end = inline_graphics.partition_point(|record| record.line.id() <= line.id());
            for record in &inline_graphics[start..end] {
                if let Some(pos) = positions.get(record.entity) {
                    if let Some(builder) = builders.get_mut(pos.page) {
                        builder.push(
                            record.entity,
                            record.owner,
                            PaintKind::VectorGraphics,
                            order,
                            &scopes,
                        );
                    }
                }
            }
            let start = text.partition_point(|record| record.first_line.id() < line.id());
            let end = text.partition_point(|record| record.first_line.id() <= line.id());
            for record in &text[start..end] {
                if let Some(pos) = positions.get(record.paragraph) {
                    if let Some(builder) = builders.get_mut(pos.page) {
                        builder.push(
                            record.paragraph,
                            record.owner,
                            PaintKind::Paragraph,
                            order,
                            &scopes,
                        );
                    }
                }
            }
        }
        _ => {}
    }
}
