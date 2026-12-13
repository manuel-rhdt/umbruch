#![cfg(feature = "png-output")]

use crate::common;

use std::io::Cursor;

use assert_cmd::prelude::*;
use predicates::prelude::*;

#[test]
fn opaque_rectangles_hide_covered_fills_at_fractional_edges() -> Result<(), Box<dyn std::error::Error>> {
    let dir = common::tmp_dir(module_path!());
    let paint = |name, behind, front_style| -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let input = dir.join(format!("occlusion-{name}.html"));
        std::fs::write(&input, format!(r#"<!doctype html>
            <style>
                @page {{ size: 32px 24px; margin: 0 }}
                body {{ margin: 0 }}
                div {{ position: absolute; left: 4.25px; top: 5.25px; width: 16.5px; height: 10.5px }}
            </style>
            {behind}<div style="{front_style}"></div>"#))?;
        let output = common::umbruch()?
            .args(["--pages", "1", "--png-dpi", "96"])
            .arg(input)
            .arg("-")
            .assert()
            .success();
        let mut reader = png::Decoder::new(Cursor::new(&output.get_output().stdout)).read_info()?;
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut pixels)?;
        assert_eq!(frame.color_type, png::ColorType::Rgba);
        Ok(pixels)
    };

    let red = r#"<div style="background: red"></div>"#;
    let blue = "background: blue";
    let reference = paint("reference", "", blue)?;
    assert!(reference.chunks_exact(4).any(|pixel| (1..255).contains(&pixel[3])));
    let covered = paint("covered", red, blue)?;
    assert!(covered == reference, "the hidden red fill changes the blue edge");

    let wider = r#"<div style="background: red; width: 18.5px"></div>"#;
    let visible = paint("protruding", wider, blue)?;
    assert!(visible.chunks_exact(4).any(|pixel| pixel == [255, 0, 0, 255]));

    let translucent = paint("translucent", red, "background: rgb(0 0 255 / 50%)")?;
    assert!(translucent.chunks_exact(4).any(|pixel| pixel[0] > 0 && pixel[2] > 0 && pixel[3] == 255));

    let rounded = paint("rounded", red, "background: blue; border-radius: 6px")?;
    assert!(rounded.chunks_exact(4).any(|pixel| pixel[0] > 0 && pixel[3] > 0));

    let translated = paint("translated", red, "background: blue; transform: translateX(2px)")?;
    assert!(translated.chunks_exact(4).any(|pixel| pixel == [255, 0, 0, 255]));
    Ok(())
}

#[test]
fn paints_selected_and_all_pages_at_the_requested_resolution() -> Result<(), Box<dyn std::error::Error>>
{
    let input = crate::common::tmp_dir(module_path!()).join("png-pages.html");
    let image = input.with_extension("png");
    let mut encoder = png::Encoder::new(std::fs::File::create(image)?, 1, 1);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&[0, 255, 0])?;
    writer.finish()?;
    std::fs::write(
        &input,
        r#"<!doctype html>
        <style>
          @page { size: 120px 96px; margin: 0 }
          body, p { margin: 0 }
          .patch { width: 20px; height: 20px; background: red }
          .second { break-before: page }
          .second .patch { background: blue; opacity: .5; transform: translateX(10px) }
          p { font: 18px "DejaVu Sans" }
          img { display: block; margin-left: 80px; width: 16px; height: 16px }
        </style>
        <section><div class="patch"></div></section>
        <section class="second"><div class="patch"></div><p>Shaped text</p><img src="png-pages.png"></section>"#,
    )?;
    let result = common::umbruch()?
        .args(["--pages", "2", "--png-dpi", "192"])
        .arg(&input)
        .arg("-")
        .assert()
        .success();
    let mut reader = png::Decoder::new(Cursor::new(&result.get_output().stdout)).read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut pixels)?;
    assert_eq!((frame.width, frame.height), (240, 192));
    assert_eq!(frame.color_type, png::ColorType::Rgba);
    assert_eq!(reader.info().pixel_dims.unwrap().xppu, 7559);
    let pixel = |x: usize, y: usize| &pixels[(y * 240 + x) * 4..][..4];
    assert_eq!(pixel(5, 5)[3], 0);
    let patch = pixel(30, 10);
    assert_eq!(&patch[..3], &[0, 0, 255]);
    assert!((127..=128).contains(&patch[3]));
    assert!(
        pixels[40 * 240 * 4..]
            .chunks_exact(4)
            .any(|pixel| pixel == [0, 0, 0, 255])
    );
    assert!(
        pixels
            .chunks_exact(4)
            .any(|pixel| pixel == [0, 255, 0, 255])
    );

    let stem = format!("png-batch-{}", std::process::id());
    let output = input.with_file_name(format!("{stem}.PNG"));
    common::umbruch()?
        .args(["--png-dpi", "192"])
        .arg(&input)
        .arg(&output)
        .assert()
        .success()
        .stdout(predicate::str::is_empty());
    let page_path = |page| output.with_file_name(format!("{stem}-{page}.png"));
    let first = std::fs::read(page_path(1))?;
    let second = std::fs::read(page_path(2))?;
    assert!(first.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert_ne!(first, second);
    assert_eq!(second, result.get_output().stdout);
    assert!(!page_path(3).exists());
    assert!(!output.exists());
    std::fs::remove_file(page_path(1))?;
    std::fs::remove_file(page_path(2))?;

    common::umbruch()?
        .args(["--pages", "2-2", "--png-dpi", "192"])
        .arg(&input)
        .arg(&output)
        .assert()
        .success();
    assert!(!page_path(1).exists());
    assert_eq!(std::fs::read(page_path(2))?, second);
    std::fs::remove_file(page_path(2))?;

    common::umbruch()?
        .args(["--pages", "1-2"])
        .arg(&input)
        .arg("-")
        .assert()
        .failure()
        .stderr(predicate::str::contains("requires a single page"));

    common::umbruch()?
        .args(["--pages", "1-3"])
        .arg(&input)
        .arg(&output)
        .assert()
        .failure()
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains("out of range"));
    assert!(!page_path(1).exists());
    Ok(())
}

#[test]
fn paints_inline_and_external_svg_paths_through_their_clip()
-> Result<(), Box<dyn std::error::Error>> {
    let input = crate::common::tmp_dir(module_path!()).join("png-svg-paths.html");
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="40" viewBox="0 0 30 20">
        <defs><clipPath id="cut"><path d="M4 3 H20 V17 H4 Z"/></clipPath></defs>
        <g transform="translate(2 1)" clip-path="url(#cut)">
          <path d="M0 0 H30 V20 H0 Z" fill="#f00"/>
          <path d="M6 10 H16" fill="none" stroke="#00f" stroke-width="2" stroke-linecap="round"/>
        </g>
        </svg>"##;
    std::fs::write(input.with_extension("svg"), svg)?;
    std::fs::write(
        &input,
        format!(
            r#"<!doctype html>
        <style>@page {{ size: 96px 136px; margin: 0 }}
        body {{ margin: 0 }} svg, img {{ display: block }}</style>
        {svg}<img src="png-svg-paths.svg" alt="Path sample">
        <img src="png-svg-paths.svg" alt="Repeated path sample">"#
        ),
    )?;
    let result = common::umbruch()?
        .args(["--pages", "1"])
        .arg(&input)
        .arg("-")
        .assert()
        .success();
    let mut reader = png::Decoder::new(Cursor::new(&result.get_output().stdout)).read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut pixels)?;
    assert_eq!((frame.width, frame.height), (96, 136));
    assert_eq!(frame.color_type, png::ColorType::Rgba);
    let pixel = |x: usize, y: usize| &pixels[(y * 96 + x) * 4..][..4];
    for y in [0, 40, 80] {
        assert_eq!(pixel(16, y + 12), &[255, 0, 0, 255]);
        assert_eq!(pixel(25, y + 22), &[0, 0, 255, 255]);
        assert_eq!(pixel(5, y + 20)[3], 0);
        assert_eq!(pixel(50, y + 22)[3], 0);
    }
    use umbruch::display_list::DisplayItem;
    use umbruch::engine::{Document, DocumentKind, Engine, EngineConfig, LayoutOptions};
    let engine = Engine::new(EngineConfig {
        system_fonts: false,
        ..EngineConfig::default()
    })?;
    let mut document = Document::new(std::fs::read_to_string(&input)?, DocumentKind::Html);
    document.base_dir = input.parent().map(std::path::Path::to_path_buf);
    let mut pages = engine
        .layout(&document, &LayoutOptions::default())?
        .into_print_pages();
    let scenes: Vec<_> = pages.pages[0]
        .display_list
        .items()
        .filter_map(|item| match item {
            DisplayItem::DrawSubscene { scene, .. } => Some(scene),
            _ => None,
        })
        .collect();
    assert_eq!(scenes.len(), 3);
    assert!(std::sync::Arc::ptr_eq(scenes[1], scenes[2]));
    Ok(())
}

#[test]
fn paints_css_gradient_backgrounds() -> Result<(), Box<dyn std::error::Error>> {
    let input = crate::common::tmp_dir(module_path!()).join("png-css-gradients.html");
    std::fs::write(
        &input,
        r#"<!doctype html>
        <style>
          @page { size: 80px 160px; margin: 0 }
          body { margin: 0 }
          div { width: 80px; height: 40px }
          .linear { background: linear-gradient(to right, transparent, blue) }
          .radial { background: radial-gradient(40px 16px, red 50%, blue 50%);
                    transform: translateX(.5px) }
          .conic { background: conic-gradient(from 90deg, red 25%, blue 25% 50%, lime 50%) }
          .repeating { background: repeating-linear-gradient(to right, red 0 10px, blue 10px 20px) }
        </style>
        <div class="linear"></div><div class="radial"></div>
        <div class="conic"></div><div class="repeating"></div>"#,
    )?;
    let result = common::umbruch()?
        .args(["--pages", "1"])
        .arg(input)
        .arg("-")
        .assert()
        .success();
    let mut reader = png::Decoder::new(Cursor::new(&result.get_output().stdout)).read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut pixels)?;
    assert_eq!((frame.width, frame.height), (80, 160));
    let pixel = |x: usize, y: usize| &pixels[(y * 80 + x) * 4..][..4];
    let red = [255, 0, 0, 255];
    let blue = [0, 0, 255, 255];

    let middle = pixel(40, 20);
    assert_eq!(&middle[..3], &[0, 0, 255]);
    assert!((125..=131).contains(&middle[3]));
    assert_eq!(pixel(55, 60), &red);
    assert_eq!(pixel(40, 70), &blue);
    let edge = pixel(0, 60);
    assert_eq!(&edge[..3], &[0, 0, 255]);
    assert!((127..=128).contains(&edge[3]));
    assert_eq!(pixel(55, 109), &red);
    assert_eq!(pixel(25, 109), &blue);
    assert_eq!(pixel(55, 91), &[0, 255, 0, 255]);
    for x in [3, 23, 43, 63] {
        assert_eq!(pixel(x, 140), &red);
        assert_eq!(pixel(x + 10, 140), &blue);
    }
    Ok(())
}

#[test]
fn paints_a_gradient_background_behind_a_border() -> Result<(), Box<dyn std::error::Error>> {
    // A border makes the padding box, which positions the gradient, smaller than the border box,
    // which it is painted into, so that the gradient repeats in the border area.
    let input = crate::common::tmp_dir(module_path!()).join("png-gradient-border.html");
    std::fs::write(
        &input,
        r#"<style>
          @page { size: 80px 60px; margin: 0 }
          body { margin: 0 }
          div { position: absolute; top: 10.25px; width: 20px; height: 20px;
                background: linear-gradient(to right, red 50%, blue 50%) }
          .bordered { left: 10.25px; border: 4px solid transparent; border-radius: 6px }
          .plain { left: 46.25px }
        </style>
        <div class="bordered"></div><div class="plain"></div>"#,
    )?;
    let result = common::umbruch()?
        .args(["--pages", "1"])
        .arg(input)
        .arg("-")
        .assert()
        .success();
    let mut reader = png::Decoder::new(Cursor::new(&result.get_output().stdout)).read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut pixels)?;
    assert_eq!((frame.width, frame.height), (80, 60));
    let pixel = |x: usize, y: usize| &pixels[(y * 80 + x) * 4..][..4];
    let red = [255, 0, 0, 255];
    let blue = [0, 0, 255, 255];

    assert_eq!(pixel(23, 20), &red, "the gradient behind the padding");
    assert_eq!(pixel(26, 20), &blue);
    assert_eq!(pixel(12, 20), &blue, "the tile to the left shows through the border");
    assert_eq!(pixel(36, 20), &red, "as does the tile to the right");
    assert_eq!(pixel(10, 10), &[0, 0, 0, 0], "outside the rounded corner");
    // The padding box of the bordered box starts where the plain box does, 32 px to its right.
    for x in 15..=32 {
        for y in 16..=28 {
            assert_eq!(pixel(x, y), pixel(x + 32, y), "at ({x}, {y})");
        }
    }
    // No seam between the tiles at the edges of the padding box.
    for (x, y) in [(14, 20), (34, 20), (24, 14), (24, 34)] {
        assert_eq!(pixel(x, y)[3], 255, "at ({x}, {y})");
    }
    assert_eq!(pixel(52, 20), &red);
    Ok(())
}

#[test]
fn svg_subscenes_paint_masks_patterns_dashes_and_foreign_content()
-> Result<(), Box<dyn std::error::Error>> {
    use umbruch::engine::{Document, DocumentKind, Engine, EngineConfig, LayoutOptions};
    let engine = Engine::new(EngineConfig { system_fonts: false, ..EngineConfig::default() })?;
    let document = Document::new(
        r##"<!doctype html>
        <style>@page { size: 96px 48px; margin: 0 } body { margin: 0 } svg { display: block }</style>
        <svg width="96" height="48">
          <defs>
            <mask id="half" maskUnits="userSpaceOnUse" x="0" y="0" width="32" height="20" mask-type="alpha">
              <rect x="4" y="2" width="12" height="14" fill="white" fill-opacity=".5"/>
            </mask>
            <pattern id="tile" patternUnits="userSpaceOnUse" width="8" height="8" patternTransform="translate(2 0)">
              <rect width="4" height="8" fill="blue"/>
            </pattern>
          </defs>
          <rect x="2" y="2" width="28" height="16" fill="red" mask="url(#half)"/>
          <rect x="32" y="2" width="24" height="16" fill="url(#tile)"/>
          <g opacity=".5">
            <rect x="60" y="2" width="16" height="16" fill="red"/>
            <rect x="68" y="2" width="16" height="16" fill="blue"/>
          </g>
          <path d="M4 28 H28" fill="none" stroke="red" stroke-width="4" stroke-dasharray="6 6"/>
          <foreignObject x="34" y="24" width="20" height="16">
            <div style="width: 20px; height: 16px; background: green"></div>
          </foreignObject>
          <text x="60" y="39" font-size="16">SVG</text>
          <rect x="4" y="36" width="12" height="10" fill="lime"/>
          <rect x="8" y="36" width="12" height="10" fill="red" style="mix-blend-mode: multiply"/>
        </svg>"##,
        DocumentKind::Html,
    );
    let png = engine.layout(&document, &LayoutOptions::default())?.into_png(1, 96)?;
    let mut reader = png::Decoder::new(Cursor::new(png)).read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut pixels)?;
    assert_eq!((frame.width, frame.height, frame.color_type), (96, 48, png::ColorType::Rgba));
    let pixel = |x: usize, y: usize| &pixels[(y * 96 + x) * 4..][..4];
    assert_eq!(pixel(9, 8)[0], 255);
    assert!((127..=128).contains(&pixel(9, 8)[3]), "{:?}", pixel(9, 8));
    assert_eq!(pixel(19, 8)[3], 0);
    assert_eq!(pixel(35, 8), &[0, 0, 255, 255]);
    assert_eq!(pixel(39, 8)[3], 0);
    assert_eq!(&pixel(71, 8)[..3], &[0, 0, 255]);
    assert!((127..=128).contains(&pixel(71, 8)[3]), "{:?}", pixel(71, 8));
    assert_eq!(pixel(6, 28), &[255, 0, 0, 255]);
    assert_eq!(pixel(13, 28)[3], 0);
    assert_eq!(pixel(42, 30), &[0, 128, 0, 255]);
    assert_eq!(pixel(10, 40), &[0, 0, 0, 255]);
    assert!((27..40).any(|y| (60..92).any(|x| pixel(x, y)[3] > 200)));
    Ok(())
}

#[test]
fn svg_luminance_masks_use_color_and_alpha() -> Result<(), Box<dyn std::error::Error>> {
    use umbruch::engine::{Document, DocumentKind, Engine, EngineConfig, LayoutOptions};
    let engine = Engine::new(EngineConfig { system_fonts: false, ..EngineConfig::default() })?;
    let document = Document::new(
        r#"<!doctype html>
        <style>@page { size: 64px 32px; margin: 0 } body { margin: 0 } svg { display: block }</style>
        <svg width="64" height="32">
          <defs>
            <linearGradient id="ramp"><stop stop-color="black"/><stop offset="1" stop-color="white"/></linearGradient>
            <mask id="luma" x="0" y="0" width="56" height="16" maskUnits="userSpaceOnUse" mask-type="luminance">
              <rect width="8" height="16" fill="black"/>
              <rect x="8" width="8" height="16" fill="white"/>
              <rect x="16" width="8" height="16" fill="red" opacity=".5"/>
              <rect x="24" width="24" height="16" fill="url(#ramp)"/>
            </mask>
          </defs>
          <g transform="translate(4 8)">
            <rect width="56" height="16" fill="blue" mask="url(#luma)"/>
          </g>
        </svg>"#,
        DocumentKind::Html,
    );
    let output = engine.layout(&document, &LayoutOptions::default())?.into_png(1, 96)?;
    let mut reader = png::Decoder::new(Cursor::new(output)).read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut pixels)?;
    let alpha = |x: usize, y: usize| pixels[(y * 64 + x) * 4 + 3];
    assert_eq!(alpha(8, 12), 0);
    assert_eq!(alpha(16, 12), 255);
    assert!((26..=28).contains(&alpha(24, 12)), "{}", alpha(24, 12));
    assert!(alpha(32, 12) < 70 && alpha(48, 12) > 200);
    assert_eq!(alpha(55, 12), 0);
    assert_eq!(alpha(16, 6), 0);
    Ok(())
}

#[test]
fn svg_subscenes_paint_interpolated_meshes() -> Result<(), Box<dyn std::error::Error>> {
    use umbruch::engine::{Document, DocumentKind, Engine, EngineConfig, LayoutOptions};
    let engine = Engine::new(EngineConfig { system_fonts: false, ..EngineConfig::default() })?;
    let document = Document::new(
        r#"<!doctype html>
        <style>@page { size: 40px 40px; margin: 0 } body { margin: 0 } svg { display: block }</style>
        <svg width="40" height="40">
          <g data-umbruch-mesh="gouraud" data-vertices="4 4 1 0 0 .5, 36 4 0 1 0 .5, 4 36 0 0 1 .5"
             data-triangles="0 1 2"></g>
        </svg>"#,
        DocumentKind::Html,
    );
    let png = engine.layout(&document, &LayoutOptions::default())?.into_png(1, 96)?;
    let mut reader = png::Decoder::new(Cursor::new(png)).read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut pixels)?;
    let pixel = |x: usize, y: usize| &pixels[(y * 40 + x) * 4..][..4];
    let near_red = pixel(8, 8);
    assert!(near_red[0] > 170 && near_red[1] > 20 && near_red[2] > 20, "{near_red:?}");
    assert!((127..=128).contains(&near_red[3]), "{near_red:?}");
    assert!(pixel(24, 8)[1] > pixel(24, 8)[0]);
    assert_eq!(pixel(35, 35)[3], 0);
    Ok(())
}

#[test]
fn paints_svg_gradients_in_a_transformed_and_clipped_subscene()
-> Result<(), Box<dyn std::error::Error>> {
    let input = crate::common::tmp_dir(module_path!()).join("png-svg-gradients.html");
    std::fs::write(
        &input,
        r##"<!doctype html>
        <style>
          @page { size: 120px 70px; margin: 0 }
          body { margin: 0 }
          svg { display: block }
        </style>
        <svg width="120" height="70" viewBox="0 0 60 35">
          <defs>
            <linearGradient id="linear" gradientUnits="userSpaceOnUse" x1="0" x2="20"
                            gradientTransform="translate(24) rotate(90)">
              <stop stop-color="red"/>
              <stop offset="1" stop-color="blue"/>
            </linearGradient>
            <radialGradient id="radial">
              <stop stop-color="red" stop-opacity=".5"/>
              <stop offset="1" stop-color="blue" stop-opacity=".5"/>
            </radialGradient>
          </defs>
          <g transform="translate(3 4)">
            <path d="M0 0 H24 V20 H0 Z M8 6 H16 V14 H8 Z" fill-rule="evenodd" fill="url(#linear)"/>
            <rect x="30" width="20" height="10" fill="url(#radial)"/>
          </g>
        </svg>"##,
    )?;
    let result = common::umbruch()?
        .env("RUST_LOG", "warn")
        .args(["--pages", "1"])
        .arg(input)
        .arg("-")
        .assert()
        .success()
        .stderr(predicate::str::contains("unsupported drawing features").not());
    let mut reader = png::Decoder::new(Cursor::new(&result.get_output().stdout)).read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut pixels)?;
    assert_eq!((frame.width, frame.height), (120, 70));
    let pixel = |x: usize, y: usize| &pixels[(y * 120 + x) * 4..][..4];
    assert!(pixel(12, 11)[0] > 225);
    assert!(pixel(12, 44)[2] > 225);
    assert_eq!(pixel(28, 28)[3], 0);
    assert_eq!(pixel(4, 28)[3], 0);
    let center = pixel(85, 17);
    assert!(center[0] > 230 && (127..=128).contains(&center[3]));
    assert!(pixel(68, 17)[2] > 215);
    Ok(())
}

#[test]
fn transformed_block_paints_above_a_later_in_flow_block() -> Result<(), Box<dyn std::error::Error>> {
    use umbruch::engine::{Document, DocumentKind, Engine, EngineConfig, LayoutOptions};

    let engine = Engine::new(EngineConfig { system_fonts: false, ..EngineConfig::default() })?;
    let document = Document::new(
        r#"<!doctype html>
        <style>
          @page { size: 64px 64px; margin: 0 }
          body { margin: 0 }
          div { width: 32px; height: 24px }
          .first { background: red; transform: translateY(12px) }
          .second { background: blue }
        </style>
        <div class="first"></div><div class="second"></div>"#.to_owned(),
        DocumentKind::Html,
    );
    let png = engine.layout(&document, &LayoutOptions::default())?.into_png(1, 96)?;
    let mut reader = png::Decoder::new(Cursor::new(png)).read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut pixels)?;
    assert_eq!((frame.width, frame.height, frame.color_type), (64, 64, png::ColorType::Rgba));
    let pixel = |y: usize| &pixels[(y * 64 + 10) * 4..][..4];
    assert_eq!(pixel(6), &[0, 0, 0, 0]);
    assert_eq!(pixel(18), &[255, 0, 0, 255]);
    assert_eq!(pixel(30), &[255, 0, 0, 255], "the transformed box covers its in-flow sibling");
    assert_eq!(pixel(42), &[0, 0, 255, 255]);
    Ok(())
}

/// A 40 x 20 image: red on the left half, blue on the right half.
const TWO_HALVES: &str = "halves.png";

/// Renders a 100 x 40 page with one 40 x 40 `<img>` at x = 30 with `style`, as pixels.
fn render_object_fit(name: &str, style: &str) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/images")
        .join(format!("_object-fit-{name}.html"));
    std::fs::write(
        &input,
        format!(
            r#"<!doctype html>
            <style>
              @page {{ size: 100px 40px; margin: 0 }}
              body {{ margin: 0 }}
              img {{ display: block; margin-left: 30px; width: 40px; height: 40px; {style} }}
            </style>
            <img src="{TWO_HALVES}">"#
        ),
    )?;
    let result = common::umbruch()?
        .args(["--pages", "1"])
        .arg(&input)
        .arg("-")
        .assert()
        .success();
    std::fs::remove_file(&input)?;
    let mut reader = png::Decoder::new(Cursor::new(&result.get_output().stdout)).read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut pixels)?;
    assert_eq!((frame.width, frame.height), (100, 40));
    Ok(pixels)
}

#[test]
fn object_fit_scales_the_image_into_its_box() -> Result<(), Box<dyn std::error::Error>> {
    let at = |pixels: &[u8], x: usize, y: usize| pixels[(y * 100 + x) * 4..][..4].to_vec();
    let (red, blue, white) = ([255, 0, 0, 255], [0, 0, 255, 255], [0, 0, 0, 0]);

    // fill (the default) stretches the 2:1 image over the square box
    let fill = render_object_fit("fill", "")?;
    assert_eq!(at(&fill, 35, 2), red);
    assert_eq!(at(&fill, 65, 37), blue);

    // contain: 40 x 20, centred vertically, the bands above and below stay empty
    let contain = render_object_fit("contain", "object-fit: contain")?;
    assert_eq!(at(&contain, 35, 20), red);
    assert_eq!(at(&contain, 65, 20), blue);
    assert_eq!(at(&contain, 35, 5), white);
    assert_eq!(at(&contain, 35, 35), white);

    // cover: 80 x 40, centred, so only the middle 40 px show, and nothing is painted outside
    let cover = render_object_fit("cover", "object-fit: cover")?;
    assert_eq!(at(&cover, 35, 20), red);
    assert_eq!(at(&cover, 65, 20), blue);
    assert_eq!(at(&cover, 20, 20), white);
    assert_eq!(at(&cover, 80, 20), white);

    // none keeps the 40 x 20 size, and object-position moves it
    let none = render_object_fit("none", "object-fit: none; object-position: left top")?;
    assert_eq!(at(&none, 35, 5), red);
    assert_eq!(at(&none, 65, 5), blue);
    assert_eq!(at(&none, 35, 30), white);

    // scale-down never enlarges; here none is the smaller image (40 x 20 in a 40 x 40 box)
    let scaled = render_object_fit("scale-down", "object-fit: scale-down; object-position: 0 100%")?;
    assert_eq!(at(&scaled, 35, 35), red);
    assert_eq!(at(&scaled, 35, 5), white);
    Ok(())
}

/// The rows (first, last) that have a pixel of the given colour in a 200 x 100 page with the
/// underlined text `style` sets, and the columns (first, last).
fn underline_rows(name: &str, style: &str) -> Result<[usize; 4], Box<dyn std::error::Error>> {
    let input = crate::common::tmp_dir(module_path!()).join(format!("png-underline-{name}.html"));
    std::fs::write(
        &input,
        format!(
            r#"<!doctype html>
            <style>
              @page {{ size: 200px 100px; margin: 0 }}
              body {{ margin: 0; font-size: 40px; line-height: 50px; color: transparent }}
              span {{ text-decoration: underline; {style} }}
            </style>
            <span>mm</span>"#
        ),
    )?;
    let result = common::umbruch()?
        .args(["--pages", "1", "--no-system-fonts"])
        .arg(&input)
        .arg("-")
        .assert()
        .success();
    let mut reader = png::Decoder::new(Cursor::new(&result.get_output().stdout)).read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut pixels)?;
    let mut bounds = [usize::MAX, 0, usize::MAX, 0];
    for y in 0..frame.height as usize {
        for x in 0..frame.width as usize {
            let pixel = &pixels[(y * frame.width as usize + x) * 4..][..4];
            if pixel[3] > 200 && pixel[0] > 200 && pixel[1] < 60 && pixel[2] < 60 {
                bounds = [bounds[0].min(y), bounds[1].max(y), bounds[2].min(x), bounds[3].max(x)];
            }
        }
    }
    Ok(bounds)
}

#[test]
fn text_decoration_color_thickness_and_underline_offset() -> Result<(), Box<dyn std::error::Error>> {
    let near = underline_rows("near", "text-decoration-color: red; text-decoration-thickness: 6px; text-underline-offset: 4px")?;
    let far = underline_rows("far", "text-decoration-color: red; text-decoration-thickness: 6px; text-underline-offset: 14px")?;
    // 6 px thick (the edges may be blended), starting at the offset
    assert!((5..=7).contains(&(near[1] - near[0] + 1)), "{near:?}");
    assert_eq!(far[0], near[0] + 10, "{near:?} {far:?}");
    // as wide as the text, in the colour that was asked for (the text itself is transparent)
    assert!(near[3] - near[2] > 20, "{near:?}");
    // a percentage refers to the font size: 25% of 40px
    let percent = underline_rows("percent", "text-decoration-color: red; text-decoration-thickness: 25%")?;
    assert!((9..=11).contains(&(percent[1] - percent[0] + 1)), "{percent:?}");
    // without a colour, the line has the colour of the text: here transparent
    let none = underline_rows("none", "text-decoration-thickness: 6px")?;
    assert_eq!(none[0], usize::MAX);
    Ok(())
}

#[test]
fn a_repeated_footer_is_at_the_bottom_of_the_page_and_the_split_row_fills_the_rest() -> Result<(), Box<dyn std::error::Error>> {
    // CSS Tables 3, 6.1: the row that is split gets all the height that is left, and the
    // footer comes directly after it, so the page ends with the footer
    let dir = common::tmp_dir(module_path!());
    let input = dir.join("split-row-footer.html");
    std::fs::write(
        &input,
        r#"<!doctype html>
        <style>
            @page { size: 200px 200px; margin: 20px }
            body { margin: 0; font: 12px/17px sans-serif }
            table { width: 100%; border-spacing: 0 }
            td { padding: 0; vertical-align: top; background: rgb(0 0 255) }
            p { margin: 0 0 9px }
            tfoot td { background: rgb(255 0 255); height: 20px }
        </style>
        <table><tbody><tr><td><p>a1</p><p>a2</p><p>a3</p><p>a4</p><p>a5</p><p>a6</p><p>a7</p><p>a8</p><p>a9</p><p>a10</p></td></tr></tbody>
        <tfoot><tr><td>foot</td></tr></tfoot></table>"#,
    )?;
    let output = common::umbruch()?
        .args(["--pages", "1", "--png-dpi", "96"])
        .arg(input)
        .arg("-")
        .assert()
        .success();
    let mut reader = png::Decoder::new(Cursor::new(&output.get_output().stdout)).read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut pixels)?;
    let width = frame.width as usize;
    let at = |x: usize, y: usize| [pixels[(y * width + x) * 4], pixels[(y * width + x) * 4 + 1], pixels[(y * width + x) * 4 + 2]];
    let rows = |colour: [u8; 3]| -> Vec<usize> { (0..frame.height as usize).filter(|&y| at(60, y) == colour).collect() };
    let footer = rows([255, 0, 255]);
    let cell = rows([0, 0, 255]);
    assert_eq!(footer.last().copied(), Some(179), "the footer ends at the bottom of the page area");
    // the cell goes on down to the footer, with no gap between them
    assert_eq!(cell.last().copied().map(|y| y + 1), footer.first().copied());
    Ok(())
}

/// The Oklab lightness and the hue (in degrees) of an sRGB pixel.
fn oklch_of(pixel: &[u8]) -> (f32, f32) {
    let decode = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    let (r, g, b) = (decode(pixel[0]), decode(pixel[1]), decode(pixel[2]));
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    let a = 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s;
    let b = 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s;
    (0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s, b.atan2(a).to_degrees())
}

#[test]
fn colors_outside_of_srgb_are_gamut_mapped_and_not_clipped() -> Result<(), Box<dyn std::error::Error>> {
    let input = crate::common::tmp_dir(module_path!()).join("png-gamut-mapping.html");
    std::fs::write(
        &input,
        r#"<!doctype html>
        <style>
          @page { size: 20px 40px; margin: 0 }
          body { margin: 0 }
          div { width: 20px; height: 20px }
          .solid { background: oklch(0.7 0.35 150) }
          .gradient { background: linear-gradient(oklch(0.7 0.35 150), oklch(0.7 0.35 150)) }
        </style>
        <div class="solid"></div><div class="gradient"></div>"#,
    )?;
    let result = common::umbruch()?.args(["--pages", "1"]).arg(input).arg("-").assert().success();
    let mut reader = png::Decoder::new(Cursor::new(&result.get_output().stdout)).read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut pixels)?;
    let pixel = |x: usize, y: usize| &pixels[(y * 20 + x) * 4..][..4];
    for (name, at) in [("solid", pixel(10, 10)), ("gradient", pixel(10, 30))] {
        let (lightness, hue) = oklch_of(at);
        // (clipping the channels of this colour gives a hue of 142.5 degrees)
        assert!((hue - 150.0).abs() < 4.0, "{name}: hue {hue} of {at:?}");
        assert!((lightness - 0.7).abs() < 0.03, "{name}: lightness {lightness} of {at:?}");
    }
    Ok(())
}
