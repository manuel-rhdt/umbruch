#![cfg(feature = "png-output")]

use std::io::{self, Cursor};
use std::time::Duration;

use umbruch::engine::{Document, DocumentKind, Engine, EngineConfig, RenderOptions};

const DPI: u32 = 96;
const SIZE: (u32, u32) = (96, 64);
const CHANNEL_TOLERANCE: u8 = 2;

type Sample = ((usize, usize), [u8; 3]);

struct Page {
    size: (u32, u32),
    pixels: Vec<[u8; 3]>,
}

fn decode_on_white(png: &[u8]) -> Result<Page, Box<dyn std::error::Error>> {
    let mut reader = png::Decoder::new(Cursor::new(png)).read_info()?;
    let mut data = vec![0; reader.output_buffer_size().ok_or("PNG too large")?];
    let frame = reader.next_frame(&mut data)?;
    let data = &data[..frame.buffer_size()];
    let pixels = match (frame.bit_depth, frame.color_type) {
        (png::BitDepth::Eight, png::ColorType::Rgb) => data
            .chunks_exact(3)
            .map(|p| [p[0], p[1], p[2]])
            .collect(),
        (png::BitDepth::Eight, png::ColorType::Rgba) => data
            .chunks_exact(4)
            .map(|p| {
                // PNG stores straight alpha. Poppler already paints over white.
                let alpha = u32::from(p[3]);
                [p[0], p[1], p[2]]
                    .map(|c| ((u32::from(c) * alpha + 255 * (255 - alpha) + 127) / 255) as u8)
            })
            .collect(),
        _ => {
            return Err(format!(
                "unexpected PNG format: {:?} {:?}",
                frame.bit_depth, frame.color_type
            )
            .into());
        }
    };
    Ok(Page { size: (frame.width, frame.height), pixels })
}

#[derive(Debug, Default)]
struct PixelDiff {
    changed: usize,
    over_tolerance: usize,
    max_channel_delta: u8,
}

fn compare_pixels(a: &Page, b: &Page, channel_tolerance: u8) -> PixelDiff {
    assert_eq!(a.size, b.size, "raster page dimensions differ");
    assert_eq!(a.pixels.len(), b.pixels.len(), "raster pixel counts differ");
    let mut diff = PixelDiff::default();
    for (a, b) in a.pixels.iter().zip(&b.pixels) {
        let delta = a
            .iter()
            .zip(b)
            .map(|(&a, &b)| a.abs_diff(b))
            .max()
            .unwrap_or(0);
        diff.changed += usize::from(delta != 0);
        diff.over_tolerance += usize::from(delta > channel_tolerance);
        diff.max_channel_delta = diff.max_channel_delta.max(delta);
    }
    diff
}

fn check_fixture(
    name: &str,
    html: &str,
    edge_pixel_budget: usize,
    samples: &[Sample],
) -> Result<(), Box<dyn std::error::Error>> {
    match std::process::Command::new("pdftoppm").arg("-v").output() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            eprintln!("skipped: pdftoppm is not installed");
            return Ok(());
        }
        result => assert!(result?.status.success(), "pdftoppm -v failed"),
    }

    let engine = Engine::new(EngineConfig {
        system_fonts: false,
        ..EngineConfig::default()
    })?;
    let document = Document::new(
        format!(
            r#"<!doctype html>
        <style>
          @page {{ size: {}px {}px; margin: 0 }}
          body {{ margin: 0 }}
        </style>
        {html}"#,
            SIZE.0, SIZE.1
        ),
        DocumentKind::Html,
    );
    let options = RenderOptions::default();
    let builtin = engine.layout(&document, &options.layout)?.into_png(1, DPI)?;
    let pdf = engine.render(&document, &options)?;
    assert_eq!(pdf.pages, 1);
    let output = assert_cmd::Command::new("pdftoppm")
        .arg("-r")
        .arg(DPI.to_string())
        .args(["-png", "-singlefile", "-f", "1", "-l", "1", "-"])
        .timeout(Duration::from_secs(30))
        .write_stdin(pdf.pdf)
        .output()?;
    assert!(
        output.status.success(),
        "pdftoppm failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let builtin = decode_on_white(&builtin)?;
    let poppler = decode_on_white(&output.stdout)?;
    assert_eq!(builtin.size, SIZE);

    let diff = compare_pixels(&builtin, &poppler, CHANNEL_TOLERANCE);
    eprintln!(
        "{name}, PNG vs PDF/Poppler at {DPI} DPI: {diff:?} across {} pixels",
        builtin.pixels.len()
    );
    assert!(
        diff.over_tolerance <= edge_pixel_budget,
        "{name}: too many differing pixels (budget {edge_pixel_budget}): {diff:?}"
    );
    // A matching pair of blank pages would also have zero differing pixels.
    for (backend, page) in [("built-in", &builtin), ("Poppler", &poppler)] {
        for &((x, y), expected) in samples {
            let actual = page.pixels[y * page.size.0 as usize + x];
            assert!(
                actual
                    .iter()
                    .zip(expected)
                    .all(|(&a, b)| a.abs_diff(b) <= CHANNEL_TOLERANCE),
                "{name}, {backend}, pixel ({x}, {y}): expected {expected:?}, got {actual:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn compares_positioned_box_paint_order() -> Result<(), Box<dyn std::error::Error>> {
    check_fixture(
        "paint order",
        r#"<style>
          div { position: absolute; width: 32px; height: 24px }
          .below { left: 12px; top: 12px; background: blue }
          .above { left: 28px; top: 20px; background: red }
        </style>
        <div class="below"></div><div class="above"></div>"#,
        256,
        &[
            ((20, 20), [0, 0, 255]),
            ((36, 28), [255, 0, 0]),
            ((80, 50), [255; 3]),
        ],
    )
}

#[test]
fn compares_rounded_borders() -> Result<(), Box<dyn std::error::Error>> {
    check_fixture(
        "rounded borders",
        r#"<style>
          div { margin: 12px; box-sizing: border-box; width: 56px; height: 36px;
                border: solid black; border-width: 4px 6px 8px 10px;
                border-left-color: blue; border-radius: 10px }
        </style><div></div>"#,
        // Poppler and Vello antialias the inner and outer curves differently.
        224,
        &[
            ((36, 13), [0; 3]),
            ((14, 30), [0, 0, 255]),
            ((36, 28), [255; 3]),
            ((12, 12), [255; 3]),
        ],
    )
}

#[test]
fn compares_blurred_shadows() -> Result<(), Box<dyn std::error::Error>> {
    // The shadow is the square from (40.5, 16.5) to (68.5, 44.5) with a deviation of 6px, and the
    // levels are 255 times what the integral of the Gaussian over it lacks of 1.
    check_fixture(
        "blurred shadow",
        r#"<style>
          div { position: absolute; left: 8px; top: 8px; width: 28px; height: 28px;
                background: #fff; box-shadow: 32.5px 8.5px 12px #000 }
        </style><div></div>"#,
        // Poppler's interpolation moves an image by up to half a sample to the right and down (by 8
        // levels at most here): the levels are compared where that does not matter.
        800,
        &[
            ((68, 30), [130; 3]),
            ((54, 44), [130; 3]),
            ((80, 30), [249; 3]),
            // the box is not over its shadow, which is cut off there
            ((34, 34), [255; 3]),
            ((90, 4), [255; 3]),
        ],
    )
}

#[test]
fn compares_opaque_and_translucent_background_colors() -> Result<(), Box<dyn std::error::Error>> {
    check_fixture(
        "background colors",
        r#"<style>
          div { position: absolute; top: 12px; width: 28px; height: 32px }
          .opaque { left: 12px; background-color: #2379b5 }
          .translucent { left: 48px; background-color: rgba(255, 0, 0, .5) }
        </style><div class="opaque"></div><div class="translucent"></div>"#,
        0,
        &[
            ((24, 24), [35, 121, 181]),
            ((60, 24), [255, 127, 127]),
            ((84, 24), [255; 3]),
        ],
    )
}

#[test]
fn compares_svg_path_fills_and_strokes() -> Result<(), Box<dyn std::error::Error>> {
    check_fixture(
        "SVG paths",
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="60" style="display:block">
          <path d="M12 46 H56 L12 10 Z" fill="red"/>
          <path d="M56 44 Q70 12 84 44" fill="none" stroke="blue" stroke-width="6"/>
        </svg>"#,
        // Allow for antialiasing differences along the diagonal and stroke.
        320,
        &[
            ((20, 32), [255, 0, 0]),
            ((70, 28), [0, 0, 255]),
            ((70, 44), [255; 3]),
        ],
    )
}

#[test]
fn compares_double_and_dashed_css_borders() -> Result<(), Box<dyn std::error::Error>> {
    check_fixture(
        "CSS border strokes",
        r#"<style>
          div { position: absolute; left: 12px; top: 12px; width: 72px; height: 24px;
                border-top: 9px double blue; border-bottom: 4px dashed red }
        </style><div></div>"#,
        96,
        &[
            ((40, 13), [0, 0, 255]),
            ((40, 16), [255; 3]),
            ((40, 19), [0, 0, 255]),
            ((15, 46), [255, 0, 0]),
            ((24, 46), [255; 3]),
            ((31, 46), [255, 0, 0]),
        ],
    )
}

#[test]
fn compares_svg_stroke_linecaps() -> Result<(), Box<dyn std::error::Error>> {
    check_fixture(
        "SVG stroke caps",
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="60" style="display:block">
          <g fill="none" stroke="blue" stroke-width="10">
            <path d="M20 14 H68" stroke-linecap="butt"/>
            <path d="M20 32 H68" stroke-linecap="round"/>
            <path d="M20 50 H68" stroke-linecap="square"/>
          </g>
        </svg>"#,
        // The curved caps are antialiased differently.
        160,
        &[
            ((30, 14), [0, 0, 255]),
            ((16, 14), [255; 3]),
            ((17, 32), [0, 0, 255]),
            ((15, 28), [255; 3]),
            ((15, 46), [0, 0, 255]),
            ((12, 50), [255; 3]),
        ],
    )
}
