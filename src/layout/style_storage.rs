//! Lowers the inherited text group into the world that lays out a document.

use std::sync::{Arc, Weak};

use rustc_hash::FxHashMap;
use specs::{
    Component, DenseVecStorage, Entities, Entity, Join, ReadStorage, World, WorldExt, WriteStorage,
};

use crate::style::properties::computed::{ComputedValues, Text};

pub(crate) type LayoutStyle = ComputedValues<Entity>;

impl Component for Text {
    type Storage = DenseVecStorage<Self>;
}

impl LayoutStyle {
    pub(crate) fn text<'a>(&self, groups: &'a ReadStorage<'_, Text>) -> &'a Text {
        groups
            .get(self.text)
            .expect("layout style has no text group")
    }
}

#[derive(Default)]
pub(super) struct TextStyleEntities {
    // The weak reference keeps the address from being reused while it is a key.
    by_identity: FxHashMap<usize, (Weak<Text>, Entity)>,
}

impl TextStyleEntities {
    pub(super) fn lower(
        &mut self,
        style: ComputedValues,
        entities: &Entities<'_>,
        groups: &mut WriteStorage<'_, Text>,
    ) -> LayoutStyle {
        let ComputedValues {
            box_,
            position,
            font,
            text,
            background,
            page,
            math,
            custom,
        } = style;
        let key = Arc::as_ptr(&text) as usize;
        let (_, text) = *self.by_identity.entry(key).or_insert_with(|| {
            let identity = Arc::downgrade(&text);
            let entity = entities.create();
            groups.insert(entity, Arc::unwrap_or_clone(text)).unwrap();
            (identity, entity)
        });
        ComputedValues {
            box_,
            position,
            font,
            text,
            background,
            page,
            math,
            custom,
        }
    }
}

/// DOM and construction styles are portable. The layout world owns the lowered groups,
/// including for SVG islands, which can inherit a DOM style from another world.
pub(super) fn lower(world: &mut World) {
    world.register::<LayoutStyle>();
    world.register::<Text>();
    world.insert(TextStyleEntities::default());

    let entities = world.entities();
    let mut source = world.write_storage::<ComputedValues>();
    let mut layouts = world.write_storage::<LayoutStyle>();
    let mut groups = world.write_storage::<Text>();
    let mut interner = world.write_resource::<TextStyleEntities>();
    for (entity, style) in (&entities, source.drain()).join() {
        layouts
            .insert(entity, interner.lower(style, &entities, &mut groups))
            .unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::parse::PropertyDeclarationBlock;
    use crate::style::properties::{computed::StyleBuilder, specified};
    use specs::Builder;

    #[test]
    fn inherited_text_shares_an_entity_and_ua_breaks_stay_on_their_box() {
        let mut builder = StyleBuilder::default();
        for declaration in PropertyDeclarationBlock::parse_inline("white-space: pre").declarations()
        {
            builder.add_declaration(declaration);
        }
        builder.add_declaration(&specified::PropertyDeclaration::Box(
            specified::Box::LineBreak(specified::LineBreak::Force),
        ));
        let parent_style = builder.build();
        let inherited_style = StyleBuilder::new(parent_style.clone()).build();
        assert!(Arc::ptr_eq(&parent_style.text, &inherited_style.text));

        let mut builder = StyleBuilder::new(parent_style.clone());
        for declaration in
            PropertyDeclarationBlock::parse_inline("white-space: normal").declarations()
        {
            builder.add_declaration(declaration);
        }
        let overridden_style = builder.build();

        let mut world = World::new();
        world.register::<ComputedValues>();
        let parent = world.create_entity().with(parent_style).build();
        let inherited = world.create_entity().with(inherited_style).build();
        let overridden = world.create_entity().with(overridden_style).build();
        lower(&mut world);

        let styles = world.read_storage::<LayoutStyle>();
        let groups = world.read_storage::<Text>();
        let parent = styles.get(parent).unwrap();
        let inherited = styles.get(inherited).unwrap();
        let overridden = styles.get(overridden).unwrap();
        assert_eq!(parent.text, inherited.text);
        assert_ne!(inherited.text, overridden.text);
        assert_eq!(parent.box_.line_break, specified::LineBreak::Force);
        assert_eq!(inherited.box_.line_break, specified::LineBreak::Normal);
        assert_eq!(
            inherited.text(&groups).white_space,
            specified::WhiteSpace::Pre
        );
        assert_eq!(
            overridden.text(&groups).white_space,
            specified::WhiteSpace::Normal
        );
    }
}
