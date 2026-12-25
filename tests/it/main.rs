//! The integration tests of Umbruch: one test binary, with a module for every area, so that the
//! library is linked once, the tests of all the areas run side by side on all cores, and the name
//! of a test says what it tests (`multicol::a_column_...`). Run one area with
//! `cargo test --test it multicol::`.
//!
//! (The web-platform-tests, `tests/wpt.rs` and `tests/wpt_reftest/main.rs`, are binaries of their own:
//! they are the long ones, and a run of them is started by itself, with its own options.)
//!
//! A module that writes files uses `common::tmp_dir(module_path!())`, a directory of its own: the
//! modules run at the same time.

#[path = "../common/mod.rs"]
mod common;

mod absolute;
mod aspect_ratio;
mod background_images;
mod bidi;
mod block_in_inline;
mod border_radius;
mod borders;
mod box_shadow;
mod cjk_line_breaking;
mod cli;
mod color;
mod conformance;
mod container_margins;
mod crop;
mod cross_references;
mod css_calc;
mod css_cascade;
mod css_nesting;
mod css_stacking;
mod css_units_and_hints;
mod css_variables;
mod decoration;
mod display_contents;
mod documents;
mod earlier_fragments;
mod emoji;
mod flex_grid;
mod flex_shorthands;
mod float_sides;
mod floats;
mod font_embedding;
mod font_face;
mod font_features;
mod font_weight;
mod forced_line_breaks;
mod footnotes;
mod foreign_object;
mod fragment_tree;
mod fragmentation;
mod gcpm_strings;
mod generated_content;
mod gradients;
mod grid_abspos;
mod grid_split;
mod cross_element_shaping;
mod hanging_punctuation;
mod soft_masks;
mod split_tables;
mod text_spacing_trim;
mod html_elements;
mod hyphenation;
mod hyphenation_limits;
mod image_profiles;
mod images;
mod inline_block;
mod inline_box_edges;
mod inline_flex_grid;
mod inline_svg;
mod justification;
mod layout_query;
mod leaders;
mod line_height_normal;
mod line_overflow;
mod counter_styles;
mod lang_dir_selectors;
mod lists;
mod logical_properties;
mod looseness;
mod mark_positioning;
mod mathml;
mod metadata;
mod multicol;
mod named_destinations;
mod nested_fragmentation;
mod nesting;
mod opacity;
mod outline;
mod overflow_visibility;
mod overflow_wrap;
mod word_break;
mod plaintext;
mod page_backgrounds;
mod page_breaks;
mod page_groups;
mod page_labels;
mod page_margins;
mod page_names;
mod page_size;
mod page_windows;
mod paint_events;
mod pandoc_tables;
mod pdf2;
mod pdfa;
mod png_output;
mod raster_comparison;
mod relative_positioning;
mod resource_access;
mod warnings;
mod robustness;
mod root_element;
mod server;
mod sizing;
mod stylesheet_confinement;
mod stylesheets;
mod svg_input;
mod svg_mesh;
mod svg_output;
mod table_anonymous;
mod table_borders;
mod table_column_width;
mod table_columns;
mod table_footer;
mod table_header;
mod table_row_height;
mod table_row_split;
mod text_properties;
mod transform;
mod varying_pages;
mod vertical_align;
mod white_space;
mod white_space_values;
mod wide_gamut;
mod writing_mode;
mod zero_height_lines;
