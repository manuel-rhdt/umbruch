#![cfg(feature = "png-output")]

use std::io::Cursor;

use umbruch::engine::{Document, DocumentKind, Engine, EngineConfig, LayoutOptions};

fn sample(html: &str) -> Result<[u8; 4], Box<dyn std::error::Error>> {
    let engine = Engine::new(EngineConfig {
        system_fonts: false,
        ..EngineConfig::default()
    })?;
    let document = Document::new(
        format!(
            r#"<!doctype html><style>
            @page {{ size: 64px 64px; margin: 0 }}
            body {{ margin: 0 }}
            .layer {{ position: absolute; top: 0; left: 0; width: 24px; height: 24px }}
            </style>{html}"#
        ),
        DocumentKind::Html,
    );
    let png = engine
        .layout(&document, &LayoutOptions::default())?
        .into_png(1, 96)?;
    let mut reader = png::Decoder::new(Cursor::new(png)).read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut pixels)?;
    assert_eq!(
        (frame.width, frame.height, frame.color_type),
        (64, 64, png::ColorType::Rgba)
    );
    let offset = (10 * 64 + 10) * 4;
    Ok(pixels[offset..offset + 4].try_into()?)
}

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

#[test]
fn sorts_positive_and_negative_contexts_in_their_css_phases()
-> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(
        sample(
            r#"
        <div class="layer" style="background: red; z-index: 2"></div>
        <div class="layer" style="background: blue; z-index: 1"></div>
    "#
        )?,
        RED
    );
    assert_eq!(
        sample(
            r#"
        <div style="background: blue; width: 24px; height: 24px"></div>
        <div class="layer" style="background: red; z-index: -1"></div>
    "#
        )?,
        BLUE
    );
    Ok(())
}

#[test]
fn auto_and_zero_differ_for_positioned_descendants() -> Result<(), Box<dyn std::error::Error>> {
    for (stack_level, expected) in [("auto", RED), ("0", BLUE)] {
        let pixel = sample(&format!(
            r#"
            <div style="position: relative; z-index: {stack_level}">
                <div class="layer" style="background: red; z-index: 999"></div>
            </div>
            <div class="layer" style="background: blue; z-index: 1"></div>
        "#
        ))?;
        assert_eq!(pixel, expected, "parent z-index: {stack_level}");
    }
    Ok(())
}

#[test]
fn opacity_contains_a_high_z_descendant_hoisted_to_another_box()
-> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(
        sample(
            r#"
        <div style="position: relative">
            <div style="opacity: .5">
                <div class="layer" style="background: red; z-index: 999"></div>
            </div>
            <div class="layer" style="background: blue; z-index: 1"></div>
        </div>
    "#
        )?,
        BLUE
    );
    Ok(())
}

#[test]
fn equal_stack_levels_follow_tree_order_across_hoisting() -> Result<(), Box<dyn std::error::Error>>
{
    assert_eq!(
        sample(
            r#"
        <div style="position: relative">
            <div><div class="layer" style="background: red; z-index: 1"></div></div>
            <div style="position: relative; z-index: 1; background: blue; width: 24px; height: 24px"></div>
        </div>
    "#
        )?,
        BLUE
    );
    Ok(())
}

#[test]
fn opacity_applies_once_to_overlapping_children() -> Result<(), Box<dyn std::error::Error>> {
    let [red, green, blue, alpha] = sample(
        r#"
        <div style="opacity: .5">
            <div class="layer" style="background: blue"></div>
            <div class="layer" style="background: red"></div>
        </div>
        "#,
    )?;
    assert_eq!([red, green, blue], [255, 0, 0]);
    assert!((127..=128).contains(&alpha), "group alpha was {alpha}");
    Ok(())
}

#[test]
fn background_blends_are_isolated_from_the_page() -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(
        sample(
            r#"
        <div class="layer" style="background: blue"></div>
        <div class="layer" style="
            background-image: linear-gradient(red, red);
            background-blend-mode: multiply;
        "></div>
        "#,
        )?,
        RED
    );
    assert_eq!(
        sample(
            r#"
        <div class="layer" style="
            background: linear-gradient(red, red), lime;
            background-blend-mode: multiply;
        "></div>
        "#,
        )?,
        [0, 0, 0, 255]
    );
    Ok(())
}

#[test]
fn floats_are_painted_above_the_backgrounds_of_the_blocks_that_follow() -> Result<(), Box<dyn std::error::Error>> {
    // (CSS 2, Appendix E: the blocks' backgrounds are step 4 and the floats are step 5)
    assert_eq!(
        sample(
            r#"
        <div style="float: left; width: 30px; height: 30px; background: red"></div>
        <div style="height: 30px; background: blue"></div>
    "#
        )?,
        RED
    );
    // a positioned box is above a float, and a float above the content of the blocks
    assert_eq!(
        sample(
            r#"
        <div style="float: left; width: 30px; height: 30px; background: blue"></div>
        <div class="layer" style="background: red"></div>
    "#
        )?,
        RED
    );
    Ok(())
}

#[test]
fn inline_blocks_are_painted_above_the_backgrounds_of_the_blocks_that_follow() -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(
        sample(
            r#"
        <div style="line-height: 0"><div style="display: inline-block; width: 30px; height: 30px; background: red"></div></div>
        <div style="height: 30px; margin-top: -30px; background: blue"></div>
    "#
        )?,
        RED
    );
    Ok(())
}

#[test]
fn flex_items_paint_like_inline_blocks_and_their_z_index_counts_without_a_position()
-> Result<(), Box<dyn std::error::Error>> {
    let flex = |first: &str| {
        sample(&format!(
            r#"<div style="display: flex">
                <div style="width: 30px; height: 30px; background: red; {first}"></div>
                <div style="width: 30px; height: 30px; margin-left: -30px; background: blue"></div>
            </div>"#
        ))
    };
    // (in tree order the second item is above the first)
    assert_eq!(flex("")?, BLUE);
    assert_eq!(flex("z-index: 1")?, RED);
    Ok(())
}

#[test]
fn the_collapsed_borders_of_a_table_are_in_front_of_the_blocks_in_its_cells() -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(
        sample(
            r#"
        <table style="border-collapse: collapse; margin: 0">
          <td style="border: 20px solid blue; padding: 0">
            <div style="border: 20px solid red; margin: -20px"></div>
          </td>
        </table>
    "#
        )?,
        BLUE
    );
    Ok(())
}
