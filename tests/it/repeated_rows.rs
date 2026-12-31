//! The header and footer rows that a table repeats look like the ones that they repeat, whatever is in them.

#![cfg(feature = "png-output")]

use umbruch::engine::RenderOptions;

use crate::fixed_boxes::{Pages, document, engine, paint};

/// Pages of 100 by 100 pixels: header rows, ten body rows of 6 pixels each, and footer rows. The header and the footer are 20
/// pixels high, less than a quarter of the page.
const TABLE: &str = "@page { size: 100px 100px; margin: 0 }
    table { border-spacing: 0; width: 100% } td, th { padding: 0; font: 10px/10px sans-serif; text-align: left; vertical-align: top }
    thead > tr > *, tfoot > tr > * { height: 20px } table > tbody > tr > td { height: 6px; line-height: 6px }";

fn table(header: &str, footer: &str, rows: usize) -> String {
    let rows = "<tr><td><td>".repeat(rows);
    format!("<table><thead><tr>{header}</thead><tfoot><tr>{footer}</tfoot><tbody>{rows}</tbody></table>")
}

/// The part of a page from `top` to `bottom`, and how many pixels of it are painted.
fn part(pages: &Pages, page: usize, top: usize, bottom: usize) -> (&[u8], usize) {
    let (width, pixels) = &pages.0[page];
    let row = *width as usize * 4;
    let part = &pixels[top * row..bottom * row];
    (part, part.chunks(4).filter(|pixel| pixel[3] > 0).count())
}

#[test]
fn a_repeated_header_and_footer_have_everything_that_is_in_them() {
    let content = [
        ("an image", r#"<th><svg width=20 height=9><rect width=20 height=9 fill=red /></svg>"#),
        ("an image of a file", r#"<th><img alt="" src="data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='9' height='9'%3E%3Crect width='9' height='9'/%3E%3C/svg%3E">"#),
        ("a block image", r#"<th><svg style="display: block; margin: 2px" width=20 height=9><rect width=20 height=9 fill=red /></svg>"#),
        ("inline-blocks", r#"<th>a <span style="display: inline-block; background: cyan">b <i style="display: inline-block; border: 1px solid">c</i></span>"#),
        ("a positioned box in an inline-block", r#"<th>a <span style="display: inline-block; position: relative; background: cyan">b<i style="position: absolute; left: 30px; top: 4px">c</i></span>"#),
        ("opacity", r#"<th style="opacity: 0.4; background: red">a<td>b<b style="opacity: 0.5">c</b>"#),
        ("a transform", r#"<th style="background: red"><div style="transform: rotate(20deg) translateX(9px)">abc</div>"#),
        ("a clip", r#"<th><div style="overflow: hidden; height: 7px; width: 9px; background: yellow">abc<br>def</div>"#),
        ("layers", r#"<th style="position: relative"><i style="position: absolute; z-index: 2; background: red">ab</i><b style="position: absolute; z-index: 1; left: 5px; background: lime">cd</b>"#),
        ("a formula", r#"<th><math><mfrac><mi>x</mi><mrow><mn>2</mn><mo>+</mo><mi>y</mi></mrow></mfrac></math>"#),
        ("a formula on two lines", r#"<th style="width: 50px"><math style="background: yellow"><mi>x</mi><mo>=</mo><mi>a</mi><mo>+</mo><mi>b</mi><mo>+</mo><mi>c</mi><mo>+</mo><mi>d</mi></math><td>"#),
        ("a list", r#"<th><ol style="margin: 0; padding-left: 20px"><li>a<ul style="padding-left: 9px"><li>b</ul></ol>"#),
        ("inline boxes", r#"<th>a <mark>b</mark> <a href="https://example.org/"><u>c</u></a> <i style="position: relative; top: 3px">d</i>"#),
        ("floats, flex and grid", r#"<th><b style="float: right; background: red">f</b><div style="display: flex; gap: 3px"><i>a</i><i>b</i></div><td><div style="display: grid; grid-template-columns: 1fr 2fr"><i>a</i><i>b</i></div>"#),
        ("vertical text", r#"<th><div style="writing-mode: vertical-rl; height: 18px; background: cyan">ab <svg width=5 height=5><rect width=5 height=5 fill=red /></svg></div>"#),
        ("the number of a page", r##"<th><style>i::after { content: target-counter("#end", page) }</style>of <i></i>"##),
        // (the header of the table in the columns is repeated itself, in the second column)
        ("columns", r#"<th><div style="columns: 2; column-gap: 0; column-rule: 1px solid red; height: 20px; column-fill: auto"><table>
            <thead style="height: 5px"><tr><th style="height: 5px; line-height: 5px"><svg style="display: block" width=5 height=5><rect width=5 height=5 fill=red /></svg></thead>
            <tbody><tr><td>1<tr><td>2</tbody></table></div>"#),
    ];
    for (name, cells) in content {
        let pages = paint(TABLE, &format!("{}<p id=end style='position: absolute; margin: 0'></p>", table(cells, cells, 25)));
        assert_eq!(pages.0.len(), 3, "{name}");
        let (header, painted) = part(&pages, 0, 0, 20);
        assert!(painted > 5, "{name}");
        for page in 1..3 {
            assert!(part(&pages, page, 0, 20).0 == header, "the header with {name} on page {page}");
        }
        // (the last page has five rows)
        for (page, top) in [(0, 80), (1, 80), (2, 50)] {
            let (footer, footer_painted) = part(&pages, page, top, top + 20);
            assert!(footer == header, "the footer with {name} on page {page}: {footer_painted} of {painted} pixels");
        }
    }
}

#[test]
fn a_box_that_is_placed_outside_of_the_header_is_not_repeated() {
    let header = "<th>a<b style='position: absolute; left: 60px; top: 30px; width: 9px; height: 9px; background: red'><math><mn>1</mn></math></b>";
    let pages = paint(TABLE, &table(header, "<td>", 25));
    let painted: Vec<_> = (0..3).map(|page| part(&pages, page, 25, 45).1).collect();
    assert!(painted[0] >= 81, "{painted:?}");
    assert_eq!(painted[1..], [0, 0]);
}

#[test]
fn a_repeated_header_is_read_once_and_its_links_are_on_every_page() {
    let header = "<th><a href='https://example.org/'>link</a> <svg width=9 height=9 role=img aria-label=dot><rect width=9 height=9 /></svg>";
    let options = RenderOptions { no_compression: true, ..RenderOptions::default() };
    let pdf = engine().render(&document(TABLE, &table(header, "<td>", 25)), &options).unwrap().pdf;
    let pdf = String::from_utf8_lossy(&crate::common::expand_object_streams(&pdf)).into_owned();
    assert_eq!(pdf.matches("/Subtype /Link").count(), 3);
    assert_eq!(pdf.matches("/Link << /MCID").count(), 1);
    assert_eq!(pdf.matches("/Figure << /MCID").count(), 1);
}

#[test]
fn the_header_of_a_table_in_a_foreign_object_is_repeated_in_its_columns() {
    // (such content is laid out as a document of its own)
    let header = "<th><svg width=9 height=9><rect width=9 height=9 fill=red /></svg><math><mi>x</mi></math>";
    let table = table(header, "<td>", 15);
    let pages = paint(
        TABLE,
        &format!("<svg style='display: block' width=100 height=90><foreignObject width=100 height=90>
            <div xmlns='http://www.w3.org/1999/xhtml' style='columns: 2; column-gap: 0; height: 90px; column-fill: auto'>{table}</div></foreignObject></svg>"),
    );
    for x in [4, 54] {
        assert_eq!(pages.pixel(0, x, 4), [255, 0, 0, 255], "{x}");
    }
}
