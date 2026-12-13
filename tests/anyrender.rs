#![cfg(feature = "anyrender")]

use anyrender::Scene;
use anyrender::recording::RenderCommand;
use kurbo::Affine;
use umbruch::display_list::{DrawSurface, PrintPage, Rect};
use umbruch::layout::FontMap;
use umbruch::paint::paint_page;
use umbruch::style::properties::computed::PixelLength;

#[test]
fn paints_into_a_recording_scene_with_the_callers_transform() {
    let bounds = Rect {
        width: PixelLength(40.0),
        height: PixelLength(30.0),
        ..Rect::default()
    };
    let mut drawing = DrawSurface::new();
    drawing.begin_group(0.5, bounds);
    drawing.translate(PixelLength(2.0), PixelLength(3.0));
    drawing.fill_rect(bounds);
    drawing.end_group();
    let page = PrintPage {
        display_list: drawing.finish(),
        ..PrintPage::default()
    };
    let fonts = FontMap::new();
    let mut scene = Scene::new();
    paint_page(&page, &mut scene, &fonts, Affine::IDENTITY).unwrap();
    let transform = Affine::translate((14.0, 15.0)) * Affine::scale(2.0);
    paint_page(&page, &mut scene, &fonts, transform).unwrap();

    let [
        RenderCommand::PushLayer(first),
        RenderCommand::Fill(_),
        RenderCommand::PopLayer,
        RenderCommand::PushLayer(second),
        RenderCommand::Fill(fill),
        RenderCommand::PopLayer,
    ] = scene.commands.as_slice()
    else {
        panic!("expected two appended opacity groups");
    };
    assert_eq!(first.transform, Affine::IDENTITY);
    assert_eq!(second.transform, transform);
    assert_eq!(second.alpha, 0.5);
    assert_eq!(fill.transform, transform * Affine::translate((2.0, 3.0)));
}

#[test]
fn emits_color_emoji_as_scene_primitives() {
    use umbruch::engine::{Document, DocumentKind, Engine, EngineConfig, LayoutOptions};

    let engine = Engine::new(EngineConfig {
        system_fonts: false,
        ..EngineConfig::default()
    })
    .unwrap();
    let mut document = Document::new(
        "<style>@font-face { font-family: EmojiFixture; src: url(NotoColorEmoji-COLRv1-0.woff2) }          p { font: 40px EmojiFixture }</style><p>😀</p>",
        DocumentKind::Html,
    );
    document.base_dir =
        Some(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/fonts/bundled"));
    let pages = engine
        .layout(&document, &LayoutOptions::default())
        .unwrap()
        .into_print_pages();
    let mut scene = Scene::new();
    paint_page(
        &pages.pages[0],
        &mut scene,
        &pages.font_map,
        Affine::IDENTITY,
    )
    .unwrap();
    assert!(
        scene
            .commands
            .iter()
            .any(|command| matches!(command, RenderCommand::PushClipLayer(_)))
    );
    assert!(
        scene
            .commands
            .iter()
            .any(|command| matches!(command, RenderCommand::Fill(_)))
    );
    assert!(
        !scene
            .commands
            .iter()
            .any(|command| matches!(command, RenderCommand::GlyphRun(_)))
    );
}

fn recorded_bitmap(bytes: Vec<u8>) -> peniko::ImageData {
    use std::sync::Arc;
    use umbruch::image::{LoadedImage, RasterImage};

    let image = RasterImage::from_bytes(bytes).unwrap();
    let bounds = Rect {
        width: PixelLength(image.width as f32),
        height: PixelLength(image.height as f32),
        ..Rect::default()
    };
    let mut drawing = DrawSurface::new();
    drawing.image(bounds, Arc::new(LoadedImage::Raster(image)));
    let page = PrintPage {
        display_list: drawing.finish(),
        ..PrintPage::default()
    };
    let mut scene = Scene::new();
    paint_page(&page, &mut scene, &FontMap::new(), Affine::IDENTITY).unwrap();
    let [RenderCommand::Fill(fill)] = scene.commands.as_slice() else {
        panic!("expected one image fill");
    };
    let anyrender::Paint::Image(brush) = &fill.brush else {
        panic!("expected an image brush");
    };
    assert_eq!(brush.image.format, peniko::ImageFormat::Rgba8);
    assert_eq!(brush.image.alpha_type, peniko::ImageAlphaType::Alpha);
    brush.image.clone()
}

#[test]
fn decodes_jpeg_images_into_scene_brushes() {
    for (name, bytes, (width, height), expected) in [
        (
            "baseline",
            &include_bytes!("images/red.jpg")[..],
            (40, 20),
            [220, 30, 30, 255],
        ),
        (
            "progressive",
            &include_bytes!("images/progressive.jpg")[..],
            (16, 16),
            [10, 201, 10, 255],
        ),
        (
            "grayscale",
            &include_bytes!("images/gray.jpg")[..],
            (10, 10),
            [128, 128, 128, 255],
        ),
        (
            "CMYK",
            &include_bytes!("images/cmyk.jpg")[..],
            (8, 8),
            [255, 155, 155, 255],
        ),
    ] {
        let bitmap = recorded_bitmap(bytes.to_vec());
        assert_eq!((bitmap.width, bitmap.height), (width, height), "{name}");
        let center = ((height / 2 * width + width / 2) * 4) as usize;
        let pixel = &bitmap.data.as_ref()[center..center + 4];
        assert!(
            pixel
                .iter()
                .zip(expected)
                .all(|(&actual, expected)| actual.abs_diff(expected) <= 3),
            "{name}: expected {expected:?}, got {pixel:?}",
        );
    }
}

#[test]
fn preserves_png_transparency_and_sample_conversion() {
    use png::{BitDepth, ColorType};

    for (color, depth, samples, expected) in [
        (
            ColorType::Indexed,
            BitDepth::Eight,
            &[0][..],
            [255, 0, 64, 127],
        ),
        (
            ColorType::GrayscaleAlpha,
            BitDepth::Eight,
            &[41, 127][..],
            [41, 41, 41, 127],
        ),
        (
            ColorType::Rgba,
            BitDepth::Sixteen,
            &[0, 255, 128, 128, 255, 0, 64, 0][..],
            [0, 128, 255, 64],
        ),
    ] {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 1, 1);
        encoder.set_color(color);
        encoder.set_depth(depth);
        if color == ColorType::Indexed {
            encoder.set_palette(vec![255, 0, 64]);
            encoder.set_trns(vec![127]);
        }
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(samples).unwrap();
        writer.finish().unwrap();
        let bitmap = recorded_bitmap(bytes);
        assert_eq!(bitmap.data.as_ref(), &expected, "{color:?}, {depth:?}");
    }
}

#[test]
fn decodes_gif_and_webp_images_into_scene_brushes() {
    for (name, bytes) in [
        ("gif", &include_bytes!("images/gradient.gif")[..]),
        ("webp", &include_bytes!("images/alpha.webp")[..]),
    ] {
        let image = recorded_bitmap(bytes.to_vec());
        assert_eq!((image.width, image.height), (40, 20), "{name}");
        assert_eq!(image.data.data().len(), 40 * 20 * 4, "{name}");
    }
}
