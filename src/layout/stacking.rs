//! Compile ordinary block and positioned fragments in CSS painting order.
//!
//! Contexts participate as units in their parent's ordering. A positioned box with an
//! automatic stack level paints like a context, but positioned descendants still participate
//! in its enclosing real context. See CSS 2 Appendix E, steps 3 and 8.

use rustc_hash::FxHashMap;
use specs::{Entity, ReadStorage, World, WorldExt};

use super::components::{ImageBox, Paragraph, RootNode, TransformScopes, VectorGraphics};
use super::fragments::{FragmentId, FragmentKind, FragmentTree};
use super::paint_events::{PagePlan, PaintEntry};
use crate::style::properties::computed::{ColumnWidth, ComputedValues};
use crate::style::properties::specified::{ColumnCount, Display, Float, PositionSpec, StackLevel};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Phase {
    ContextBackground,
    Negative,
    BlockBackground,
    Inline,
    Zero,
    Positive,
    Margin,
}

enum Item {
    Paint(PaintEntry),
    Context(usize),
}

struct Entry {
    parent: usize,
    phase: Phase,
    level: i32,
    item: Item,
}

#[derive(Default)]
struct Compiler {
    entries: Vec<Entry>,
    effects: Vec<Option<Entity>>,
}

impl Compiler {
    fn push(&mut self, parent: usize, phase: Phase, entry: PaintEntry) {
        self.entries.push(Entry {
            parent,
            phase,
            level: 0,
            item: Item::Paint(entry),
        });
    }

    /// The context of the box whose scope `owner` is (the root context for none).
    fn context_of(&self, owner: Option<Entity>) -> usize {
        owner.map_or(0, |owner| self.effects.iter().rposition(|effect| *effect == Some(owner)).unwrap_or(0))
    }

    fn context(&mut self, parent: usize, level: i32, effect: Option<Entity>) -> usize {
        let id = self.effects.len();
        self.effects.push(effect);
        let phase = match level.cmp(&0) {
            std::cmp::Ordering::Less => Phase::Negative,
            std::cmp::Ordering::Equal => Phase::Zero,
            std::cmp::Ordering::Greater => Phase::Positive,
        };
        self.entries.push(Entry {
            parent,
            phase,
            level,
            item: Item::Context(id),
        });
        id
    }

    fn finish(mut self) -> PagePlan {
        // Tie order is the source traversal order. Pack entries into ranges for replay.
        self.entries
            .sort_by_key(|entry| (entry.parent, entry.phase, entry.level));
        let mut ranges = vec![0..0; self.effects.len()];
        for (index, entry) in self.entries.iter().enumerate() {
            let range = &mut ranges[entry.parent];
            if range.start == range.end {
                range.start = index;
            }
            range.end = index + 1;
        }
        let mut entries = vec![PaintEntry::PageBackground, PaintEntry::CanvasBackground];
        self.flatten(0, &ranges, &mut entries);
        PagePlan {
            entries,
            unplanned: Vec::new(),
        }
    }

    fn flatten(
        &self,
        context: usize,
        ranges: &[std::ops::Range<usize>],
        entries: &mut Vec<PaintEntry>,
    ) {
        if let Some(owner) = self.effects[context] {
            entries.push(PaintEntry::BeginScope(owner));
        }
        for entry in &self.entries[ranges[context].clone()] {
            match entry.item {
                Item::Context(id) => self.flatten(id, ranges, entries),
                Item::Paint(item) => entries.push(item),
            }
        }
        if let Some(owner) = self.effects[context] {
            entries.push(PaintEntry::EndScope(owner));
        }
    }
}

struct Inputs<'a, 'w> {
    tree: &'a FragmentTree,
    styles: ReadStorage<'w, ComputedValues>,
    images: ReadStorage<'w, ImageBox>,
    paragraphs: ReadStorage<'w, Paragraph>,
    graphics: ReadStorage<'w, VectorGraphics>,
    effects: &'a TransformScopes,
    root: Option<Entity>,
}

impl Inputs<'_, '_> {
    fn compile_page(&self, roots: &[FragmentId]) -> Option<PagePlan> {
        let mut by_source = FxHashMap::default();
        let mut ids = roots.to_vec();
        let mut cursor = 0;
        while let Some(&id) = ids.get(cursor) {
            let fragment = self.tree.fragment(id);
            ids.extend_from_slice(self.tree.children(id));
            cursor += 1;
            if matches!(fragment.kind, FragmentKind::Box { .. }) {
                if let Some(source) = fragment.source {
                    if by_source.insert(source, id).is_some() {
                        return None; // Multiple placements of one box require fragment-level scope links.
                    }
                    if let Some(style) = self.styles.get(source) {
                        if !matches!(
                            style.box_.display,
                            Display::Block | Display::Inline | Display::Contents
                        ) || style.page.float != Float::None
                            || !matches!(style.layout.column_count, ColumnCount::Auto)
                            || !matches!(style.layout.column_width, ColumnWidth::Auto)
                        {
                            return None;
                        }
                    }
                }
            }
        }

        // Restore the source parent of a hoisted box. The containing block located its
        // geometry, but a different ancestor can own its stack level and effects.
        let mut children = Vec::with_capacity(ids.len());
        for id in ids {
            let fragment = self.tree.fragment(id);
            let parent = if fragment.containing_block.is_some() && fragment.box_parent.is_some() {
                Some(*by_source.get(&fragment.box_parent?)?)
            } else {
                fragment.parent
            };
            children.push((parent, fragment.box_order.unwrap_or(usize::MAX), id));
        }
        children.sort_unstable();
        let mut compiler = Compiler::default();
        compiler.effects.push(None);
        self.visit_children(None, 0, 0, &children, &mut compiler);
        Some(compiler.finish())
    }

    fn visit_children(
        &self,
        parent: Option<FragmentId>,
        stacking_context: usize,
        local: usize,
        children: &[(Option<FragmentId>, usize, FragmentId)],
        compiler: &mut Compiler,
    ) {
        let start = children.partition_point(|(owner, _, _)| *owner < parent);
        for &(_, _, id) in children[start..]
            .iter()
            .take_while(|(owner, _, _)| *owner == parent)
        {
            let fragment = self.tree.fragment(id);
            let mut stacking_context = stacking_context;
            let mut local = local;
            let mut background = Phase::BlockBackground;
            // an absolutely positioned box that the `overflow` of its parent does not cut off is
            // not in the scope of the parent
            if let Some(source) = fragment.source.filter(|source| self.effects.escaped.contains(source)) {
                let scope = compiler.context_of(self.effects.scope.get(&source).copied());
                stacking_context = scope;
                local = scope;
            }
            if matches!(fragment.kind, FragmentKind::Box { .. }) {
                let source = fragment.source;
                let style = source.and_then(|entity| self.styles.get(entity));
                let positioned =
                    style.is_some_and(|style| style.box_.position != PositionSpec::Static);
                let level = match style.map(|style| style.box_.z_index) {
                    Some(StackLevel::Integer(level)) if positioned => Some(level),
                    _ => None,
                };
                let effect = source.filter(|entity| self.effects.boxes.contains_key(entity));
                if source == self.root {
                    background = Phase::ContextBackground;
                    if effect.is_some() {
                        // The root is stacked as a unit, with its own background underneath its children.
                        local = compiler.context(stacking_context, 0, effect);
                        stacking_context = local;
                    }
                } else if effect.is_some() || level.is_some() {
                    local = compiler.context(stacking_context, level.unwrap_or(0), effect);
                    stacking_context = local;
                    background = Phase::ContextBackground;
                } else if positioned {
                    local = compiler.context(stacking_context, 0, None);
                    background = Phase::ContextBackground;
                }
            }

            let is_margin = matches!(fragment.kind, FragmentKind::MarginBox);
            if let (Some(entity), Some(owner)) = (fragment.decoration, fragment.source) {
                let phase = if is_margin { Phase::Margin } else { background };
                compiler.push(local, phase, PaintEntry::Decoration { entity, owner });
            }
            if let Some(entity) = fragment.backing {
                let phase = if is_margin { Phase::Margin } else { Phase::Inline };
                if self.images.get(entity).is_some() {
                    compiler.push(local, phase, PaintEntry::Image(entity));
                }
                if self.graphics.get(entity).is_some() {
                    compiler.push(local, phase, PaintEntry::VectorGraphics(entity));
                }
                if self.paragraphs.get(entity).is_some() {
                    compiler.push(local, phase, PaintEntry::Paragraph(entity));
                }
            }
            self.visit_children(Some(id), stacking_context, local, children, compiler);
        }
    }
}

/// Each page can use the compiler independently. The renderer checks emitted command coverage
/// before using its entries, since some generated content still needs finer text ranges.
pub(crate) fn compile(world: &World) -> Option<Vec<Option<PagePlan>>> {
    let tree = world.try_fetch::<FragmentTree>()?;
    let effects = world.read_resource::<TransformScopes>();
    let inputs = Inputs {
        tree: &tree,
        styles: world.read_storage(),
        images: world.read_storage(),
        paragraphs: world.read_storage(),
        graphics: world.read_storage(),
        effects: &effects,
        root: world.read_resource::<RootNode>().0,
    };
    Some(
        tree.roots()
            .map(|roots| inputs.compile_page(roots))
            .collect(),
    )
}
