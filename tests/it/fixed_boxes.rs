//! Boxes with `position: fixed` are on every page.

#![cfg(feature = "png-output")]

use std::io::Cursor;

use umbruch::engine::{Document, DocumentKind, Engine, EngineConfig, LayoutOptions, RenderOptions};

/// The pages of a document, painted at 96 dpi.
pub(crate) struct Pages(pub(crate) Vec<(u32, Vec<u8>)>);

impl Pages {
    pub(crate) fn pixel(&self, page: usize, x: u32, y: u32) -> [u8; 4] {
        let (width, pixels) = &self.0[page];
        let at = (y * width + x) as usize * 4;
        pixels[at..at + 4].try_into().unwrap()
    }
}

pub(crate) fn engine() -> Engine {
    Engine::new(EngineConfig { system_fonts: false, ..EngineConfig::default() }).unwrap()
}

pub(crate) fn document(css: &str, body: &str) -> Document {
    Document::new(
        format!(
            "<!doctype html><html lang=en><title>t</title><style>
             @page {{ size: 60px 60px; margin: 10px }} body {{ margin: 0; font: 10px/10px sans-serif }}
             .page {{ break-after: page; height: 5px }} .f {{ position: fixed; width: 10px; height: 10px; background: red }}
             {css}</style><body>{body}"
        ),
        DocumentKind::Html,
    )
}

pub(crate) fn paint(css: &str, body: &str) -> Pages {
    let engine = engine();
    let pages = engine.layout(&document(css, body), &LayoutOptions::default()).unwrap().into_print_pages();
    let painted = (1..=pages.pages.len()).map(|page| {
        let png = pages.render_png(page, false, 96).unwrap();
        let mut reader = png::Decoder::new(Cursor::new(png)).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut pixels).unwrap();
        (frame.width, pixels)
    });
    Pages(painted.collect())
}

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const LIME: [u8; 4] = [0, 255, 0, 255];
const NOTHING: [u8; 4] = [0; 4];

const THREE_PAGES: &str = "<div class=page></div><div class=page></div><div></div>";

#[test]
fn a_fixed_box_is_on_every_page() {
    // (the second page is blank)
    let pages = paint(
        "@page :left { margin-left: 20px }",
        "<div class=f style='bottom: 0; left: 0'></div><div class=page></div><div style='break-before: right' class=page></div><p>x",
    );
    assert_eq!(pages.0.len(), 4);
    for (page, left) in [10, 20, 10, 20].into_iter().enumerate() {
        assert_eq!(pages.pixel(page, left + 1, 41), RED, "page {page}");
        assert_eq!(pages.pixel(page, left + 8, 48), RED, "page {page}");
        assert_eq!(pages.pixel(page, left - 1, 41), NOTHING, "page {page}");
        assert_eq!(pages.pixel(page, left + 11, 41), NOTHING, "page {page}");
        assert_eq!(pages.pixel(page, left + 1, 39), NOTHING, "page {page}");
    }
}

#[test]
fn a_fixed_box_can_be_in_the_page_margins() {
    let pages = paint("", &format!("<div class=f style='top: -8px; right: -8px'></div>{THREE_PAGES}"));
    for page in 0..3 {
        assert_eq!(pages.pixel(page, 50, 5), RED, "page {page}");
    }
}

#[test]
fn a_fixed_box_without_offsets_is_where_it_is_on_its_page() {
    // the box is on the second page
    let pages = paint(
        "@page :first { margin: 0 }",
        "<div class=page></div><div class=page>x<div style='margin-left: 15px'><div class=f></div></div></div><p>x",
    );
    assert_eq!(pages.0.len(), 3);
    for (page, corner) in [0, 10, 10].into_iter().enumerate() {
        assert_eq!(pages.pixel(page, corner + 16, corner + 11), RED, "page {page}");
        assert_eq!(pages.pixel(page, corner + 14, corner + 11), NOTHING, "page {page}");
        assert_eq!(pages.pixel(page, corner + 16, corner + 9), NOTHING, "page {page}");
    }
}

#[test]
fn a_fixed_box_is_laid_out_for_the_size_of_every_page() {
    // the content areas are 60 by 60, 40 by 40 and 40 by 20 pixels large
    let pages = paint(
        "@page :first { margin: 0 } @page low { size: 60px 40px } .low { page: low }",
        "<div class=f style='left: 0; right: 0; bottom: 0; width: auto; height: 50%'>
           <div class=f style='right: 0; top: 0; background: blue'></div></div>
         <div class=page></div><div class=page></div><div class='page low'></div><div class=low style='text-align: center'>x</div>",
    );
    assert_eq!(pages.0.len(), 4);
    for (page, (left, right, top, bottom)) in [(0, 60, 0, 60), (10, 50, 10, 50), (10, 50, 10, 30), (10, 50, 10, 30)].into_iter().enumerate() {
        let middle = (top + bottom) / 2;
        assert_eq!(pages.pixel(page, left, middle), RED, "page {page}");
        assert_eq!(pages.pixel(page, right - 1, bottom - 1), RED, "page {page}");
        // the box in the other one is in the page, too, and painted with it
        assert_eq!(pages.pixel(page, right - 1, top), BLUE, "page {page}");
        assert_eq!(pages.pixel(page, left, middle - 1), NOTHING, "page {page}");
        if page > 0 {
            assert_eq!(pages.pixel(page, left - 1, bottom - 1), NOTHING, "page {page}");
            assert_eq!(pages.pixel(page, right, bottom - 1), NOTHING, "page {page}");
        }
    }
}

#[test]
fn a_repeated_box_has_its_place_in_the_painting_order() {
    for css in ["", "@page :first { margin: 5px }"] {
        let pages = paint(
            css,
            &format!(
                "<div class=f style='top: 0; left: 0; z-index: -1'></div>
                 <div class=f style='top: 0; left: 20px'></div>
                 <style>.page, .last {{ height: 10px; width: 30px; background: blue }}</style>
                 <div class=page></div><div class=page></div><div class=last></div>
                 <div class=f style='top: 0; left: 25px; background: lime'></div>"
            ),
        );
        for page in 0..3 {
            let corner = if page == 0 && !css.is_empty() { 5 } else { 10 };
            assert_eq!(pages.pixel(page, corner + 5, corner + 5), BLUE, "page {page}");
            assert_eq!(pages.pixel(page, corner + 22, corner + 5), RED, "page {page}");
            assert_eq!(pages.pixel(page, corner + 28, corner + 5), LIME, "page {page}");
        }
    }
}

#[test]
fn the_effects_of_a_fixed_box_are_on_every_page() {
    for css in ["", "@page :first { margin: 5px }"] {
        let pages = paint(
            css,
            &format!(
                "<div class=f style='top: 0; left: 0; transform: translate(10px, 20px)'></div>
                 <div class=f style='top: 0; left: 0; opacity: .5'></div>
                 <div style='opacity: .5'><div class=f style='top: 0; left: 20px'></div></div>
                 <div class=f style='top: 30px; left: 0; overflow: hidden'><div style='width: 30px; height: 5px; background: blue'></div></div>
                 {THREE_PAGES}"
            ),
        );
        for page in 0..3 {
            let corner = if page == 0 && !css.is_empty() { 5 } else { 10 };
            let pixel = |x: u32, y: u32| pages.pixel(page, corner + x, corner + y);
            assert_eq!(pixel(15, 25), RED, "page {page}");
            assert!((127..=128).contains(&pixel(5, 5)[3]), "page {page}: {:?}", pixel(5, 5));
            assert!((127..=128).contains(&pixel(25, 5)[3]), "page {page}: {:?}", pixel(25, 5));
            assert_eq!(pixel(5, 32), BLUE, "page {page}");
            assert_eq!(pixel(12, 32), NOTHING, "page {page}");
        }
    }
}

/// Fixed boxes with a bit of everything.
const CONTENT: &str = r##"
    <style>.f { background: none; width: auto; height: auto; }</style>
    <div class=f style="top: 0; left: 0; right: 0; border-bottom: 1px solid; text-align: justify">
      <img alt="" src="data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='9' height='9'%3E%3Crect width='6' height='9' fill='green'/%3E%3C/svg%3E">
      <a href="https://example.org/">link</a> <svg width=8 height=8><circle cx=4 cy=4 r=4 fill=red /></svg>
      <span style="display: inline-block; background: cyan; position: relative">in<b style="position: absolute; left: 3px; top: 3px">ab</b></span>
      <span style="background: yellow; padding: 0 2px">words that go on on a second line</span>
      <math><mfrac><mi>x</mi><mrow><mn>2</mn><mo>+</mo><mi>y</mi></mrow></mfrac></math>
      <style>.r::after { content: target-counter("#end", page) }</style><span class=r></span></div>
    <table class=f style="bottom: 0; width: 100%; border-collapse: collapse"><caption>cap</caption>
      <tr><td style="border: 2px solid red">a<td style="border: 1px solid; width: 40%" rowspan=2>b<tr><td>c</table>
    <div class=f style="bottom: 30px; right: 0; width: 60%; columns: 2; column-gap: 4px; column-rule: 1px solid">one two three four five six</div>
    <div class=f dir=rtl style="display: flex; left: 0; right: 20%; bottom: 60px; gap: 5px"><b>one</b><i style="margin-right: auto">two</i></div>
    <div class=f style="display: grid; grid-template-columns: 1fr 2fr; left: 10%; right: 10%; bottom: 75px"><span>g</span><span>h</span></div>"##;

#[test]
fn a_box_is_the_same_whichever_page_it_is_laid_out_for_first() {
    // on the second page, it is the one of the first page that is repeated, or it has a layout of its own
    let body = format!("{CONTENT}<div class=page>1</div><div class=page>2</div><div id=end>3</div>");
    let size = "@page { size: 200px 200px }";
    let repeated = paint(size, &body);
    let own = paint(&format!("{size} @page :first {{ margin: 30px }}"), &body);
    for page in 1..3 {
        assert!(repeated.0[page].1.chunks(4).filter(|pixel| pixel[3] > 0).count() > 1000);
        assert!(repeated.0[page] == own.0[page], "page {page}");
    }
    assert!(repeated.0[0] != own.0[0]);
}

#[test]
fn the_links_of_a_fixed_box_are_on_every_page_and_its_text_is_read_once() {
    for css in ["", "@page :first { margin: 5px }"] {
        let body = format!("<div class=f style='top: 0; left: 0; width: auto'><a href='https://example.org/'>link</a></div>{THREE_PAGES}");
        let options = RenderOptions { no_compression: true, ..RenderOptions::default() };
        let pdf = engine().render(&document(css, &body), &options).unwrap().pdf;
        let pdf = String::from_utf8_lossy(&crate::common::expand_object_streams(&pdf)).into_owned();
        assert_eq!(pdf.matches("/Subtype /Link").count(), 3, "{css}");
        assert_eq!(pdf.matches("/Link << /MCID").count(), 1, "{css}");
    }
}
