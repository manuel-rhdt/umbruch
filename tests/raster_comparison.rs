#![cfg(feature = "png-output")]

use std::io::{self, Cursor};
use std::time::Duration;

use umbruch::engine::{Document, DocumentKind, Engine, EngineConfig, RenderOptions};

const DPI: u32 = 96;
const SIZE: (u32, u32) = (96, 64);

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
        _ => return Err(format!("unexpected PNG format: {:?} {:?}", frame.bit_depth, frame.color_type).into()),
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

#[test]
fn compares_builtin_png_with_pdf_rasterized_by_poppler() -> Result<(), Box<dyn std::error::Error>> {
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
        r#"<!doctype html>
        <style>
          @page { size: 96px 64px; margin: 0 }
          body { margin: 0 }
          div { position: absolute; width: 32px; height: 24px }
          .below { left: 12px; top: 12px; background: blue }
          .above { left: 28px; top: 20px; background: red }
        </style>
        <div class="below"></div><div class="above"></div>"#,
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

    let diff = compare_pixels(&builtin, &poppler, 2);
    eprintln!(
        "PNG vs PDF/Poppler at {DPI} DPI: {diff:?} across {} pixels",
        builtin.pixels.len()
    );
    // Allow about one pixel along the rectangle edges for differences in edge rasterization.
    assert!(diff.over_tolerance <= 256, "too many differing pixels: {diff:?}");
    // A matching pair of blank pages would also have zero differing pixels.
    for page in [&builtin, &poppler] {
        let pixel = |x, y| page.pixels[y * SIZE.0 as usize + x];
        assert_eq!(pixel(20, 20), [0, 0, 255]);
        assert_eq!(pixel(36, 28), [255, 0, 0]);
        assert_eq!(pixel(80, 50), [255, 255, 255]);
    }
    Ok(())
}
