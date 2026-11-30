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
        "<style>@font-face { font-family: EmojiFixture; src: url(NotoColorEmoji-COLRv1.ttf) }          p { font: 40px EmojiFixture }</style><p>😀</p>",
        DocumentKind::Html,
    );
    document.base_dir =
        Some(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/fonts/src"));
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
