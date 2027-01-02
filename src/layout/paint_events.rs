//! The page plan: what a page paints, in the order of CSS painting (made by `stacking`).

use specs::Entity;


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
    /// A box with `position: fixed` that is laid out on another page, with everything in it.
    Fixed(Entity),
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
    Fixed,
}

#[derive(Debug, Default)]
pub struct PagePlan {
    pub entries: Vec<PaintEntry>,
    /// The parts that the page has of the boxes whose `overflow` clips: a box that is split over pages or columns
    /// clips its content on every page. (The entities have the position and the decoration of the parts.)
    pub clipping: rustc_hash::FxHashMap<Entity, Vec<Entity>>,
}

#[derive(Debug, Default)]
pub struct PaintPlan {
    pub pages: Vec<PagePlan>,
    /// What is in each of the [`FixedBoxes`](super::components::FixedBoxes).
    pub fixed: Vec<PagePlan>,
}

