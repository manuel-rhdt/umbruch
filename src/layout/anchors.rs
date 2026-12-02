use std::collections::{BTreeMap, HashMap};

use specs::{Entity, ReadStorage, World, WorldExt};

use crate::style::properties::specified::Display;
use crate::tree::{DomRef, TreeLinked};

use super::components::{GoToDestination, NamedDestinations, Position, TextRun};
use crate::PixelLength as Px;

pub(super) fn id(element: &crate::parser::ElementData) -> Option<String> {
    crate::tagging::attribute(element, "id").filter(|id| !id.is_empty())
}

/// The sources of each inline anchor, in logical order, before its inline box is flattened
/// into a paragraph. This includes generated pieces such as the strut of an empty inline.
#[derive(Default)]
pub(super) struct InlineSources(pub HashMap<Entity, Vec<Entity>>);

#[derive(Clone, Copy)]
struct InlinePoint {
    line: Entity,
    start: usize,
    offset: (Px, Px),
}

/// Text pieces have no Position of their own. Keep the start of the first laid-out piece of
/// each text run that can be an anchor, relative to its line's position.
#[derive(Default)]
pub struct InlinePoints(HashMap<Entity, Option<InlinePoint>>);

impl InlinePoints {
    pub fn new(world: &World, dom: &DomRef) -> Self {
        let sources = world.read_resource::<InlineSources>();
        let text = world.read_storage::<TextRun>();
        let mut points = Self::default();
        for &source in sources.0.values().flatten() {
            if text.contains(source) {
                points.0.insert(source, None);
            }
        }
        // A display: contents element has its children in its place, including bare text.
        visit_targets(dom, &mut |_, node| {
            if is_contents(node) {
                for child in TreeLinked::children(node) {
                    points.track_contents(&child, &text);
                }
            }
        });
        points
    }

    fn track_contents(&mut self, node: &DomRef, text: &ReadStorage<TextRun>) {
        if let Some(entity) = node.layout_entity.get().map(|entity| entity.0)
            && text.contains(entity)
        {
            self.0.insert(entity, None);
        } else if has_inline_contents(node) {
            for child in TreeLinked::children(node) {
                self.track_contents(&child, text);
            }
        }
    }

    pub fn tracks(&self, entity: Entity) -> bool {
        self.0.contains_key(&entity)
    }

    pub fn record(&mut self, entity: Entity, line: Entity, start: usize, offset: (Px, Px)) {
        if let Some(point) = self.0.get_mut(&entity) {
            // Lines arrive in logical order, but their bidi pieces arrive in visual order.
            if point.is_none_or(|point| point.line == line && start < point.start) {
                *point = Some(InlinePoint { line, start, offset });
            }
        }
    }
}

fn visit_targets(node: &DomRef, f: &mut impl FnMut(String, &DomRef)) {
    if let Some(element) = node.clone().into_element_ref()
        && let Some(id) = id(&element)
    {
        f(id, node);
    }
    for child in TreeLinked::children(node) {
        visit_targets(&child, f);
    }
}

fn is_contents(node: &DomRef) -> bool {
    node.style().is_some_and(|style| style.box_.display == Display::Contents)
}

fn has_inline_contents(node: &DomRef) -> bool {
    node.style().is_some_and(|style| matches!(style.box_.display, Display::Inline | Display::Contents))
}

pub(super) fn destinations(world: &World, dom: &DomRef) -> NamedDestinations {
    let positions = world.read_storage::<Position>();
    let text = world.read_storage::<TextRun>();
    let sources = world.try_fetch::<InlineSources>();
    let points = world.try_fetch::<InlinePoints>();
    let placed = |entity| {
        if let Some(&Position { page, x, y, .. }) = positions.get(entity) {
            return Some(GoToDestination { page, x, y });
        }
        let point = points.as_ref()?.0.get(&entity)?.as_ref()?;
        let &Position { page, x, y, .. } = positions.get(point.line)?;
        Some(GoToDestination { page, x: x + point.offset.0, y: y + point.offset.1 })
    };

    let first = |node: &DomRef| {
        let entity = node.layout_entity.get()?.0;
        placed(entity).or_else(|| sources.as_ref()?.0.get(&entity)?.iter().copied().find_map(placed))
    };

    fn locate(node: &DomRef, first: &impl Fn(&DomRef) -> Option<GoToDestination>) -> Option<GoToDestination> {
        first(node).or_else(|| {
            if has_inline_contents(node) {
                TreeLinked::children(node).find_map(|child| locate(&child, first))
            } else {
                None
            }
        })
    }

    // Empty inline boxes between blocks can be discarded without a line. Anchor them to
    // adjacent content in that case, without creating an extra line or a break opportunity.
    let at_block_boundary = |node: &DomRef| {
        let entity = node.layout_entity.get()?.0;
        let pieces = sources.as_ref()?.0.get(&entity)?;
        if !pieces.iter().all(|&piece| text.get(piece).is_some_and(|run| run.text.is_empty())) {
            return None;
        }
        let locate_sibling = |sibling| locate(&sibling, &first);
        node.following_siblings()
            .find_map(locate_sibling)
            .or_else(|| node.preceding_siblings().find_map(locate_sibling))
            .or_else(|| first(&node.parent()?))
    };

    let mut destinations = BTreeMap::new();
    visit_targets(dom, &mut |id, node| {
        if let Some(destination) = locate(node, &first).or_else(|| at_block_boundary(node)) {
            destinations.entry(id).or_insert(destination);
        }
    });
    NamedDestinations(destinations)
}
