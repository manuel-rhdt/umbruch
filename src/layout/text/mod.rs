pub mod autospace;
pub mod clusters;
mod embedded;
pub mod fallback;
mod fallback_data;
pub mod font;
pub mod font_matching;
pub mod segment;
pub mod segment_break;
mod shape;
pub mod woff;
pub mod transform;
pub mod whitespace;

pub use font::Font;
pub use shape::{
    GlyphInfo, GlyphPosition, GlyphRange, GlyphStore, RunGlyphs, StoredGlyph, half_spacing, hyphen_character, is_invisible_formatting, shape, shape_directed,
    shape_directed_into, shape_in_context_into, shape_hyphenated_into, shape_with_levels, shape_with_levels_into, with_shaped, with_shaped_hyphenated,
};
