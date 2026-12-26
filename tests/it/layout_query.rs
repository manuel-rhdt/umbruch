//! `LayoutResult::query`: the elements that match a CSS selector, and where their boxes were put.

use serde_json::Value;
use umbruch::engine::{Document, DocumentKind, Engine, EngineConfig, LayoutOptions, LayoutResult};
use umbruch::layout::query::QueryOptions;

fn engine() -> Engine {
    Engine::new(EngineConfig { system_fonts: false, ..EngineConfig::default() }).unwrap()
}

/// 300 x 200 pixel pages with a 20px margin: 160 pixels of room for the content of a page.
fn layout(body: &str) -> LayoutResult {
    let html = format!(
        "<!DOCTYPE html><html><head><style>@page {{ size: 300px 200px; margin: 20px }} body {{ margin: 0; font-size: 12px }}</style></head><body>{body}</body></html>"
    );
    let options = LayoutOptions { page: Some((300.0, 200.0)), ..LayoutOptions::default() };
    engine().layout(&Document::new(&html, DocumentKind::Html), &options).unwrap()
}

fn options(attributes: &[&str], lines: bool) -> QueryOptions {
    QueryOptions { attributes: attributes.iter().map(|name| name.to_string()).collect(), lines }
}

fn long_paragraph() -> String {
    "Lorem ipsum dolor sit amet consectetur adipiscing elit. ".repeat(60)
}

fn number(value: &Value, key: &str) -> f64 {
    value[key].as_f64().unwrap_or_else(|| panic!("{key} in {value}"))
}

#[test]
fn elements_come_back_in_document_order_with_the_attributes_asked_for() {
    let result = layout(r#"<h1 data-line="0">A</h1><p data-line="2">B</p><div><p data-line="4" class="x">C</p></div><p>no attribute</p>"#);
    let found = result.query("[data-line]", &options(&["data-line", "class"], false)).unwrap();
    let lines: Vec<_> = found.iter().map(|e| e["attributes"]["data-line"].as_str().unwrap()).collect();
    assert_eq!(lines, ["0", "2", "4"]);
    let tags: Vec<_> = found.iter().map(|e| e["tag"].as_str().unwrap()).collect();
    assert_eq!(tags, ["h1", "p", "p"]);
    // only the attributes that the element has, and no `lines` unless asked for
    assert!(found[0]["attributes"].get("class").is_none());
    assert_eq!(found[2]["attributes"]["class"], "x");
    assert!(found[0].get("lines").is_none());
    // they are placed one below the other
    let y = |i: usize| number(&found[i]["fragments"][0], "y");
    assert!(y(0) < y(1) && y(1) < y(2));
}

#[test]
fn a_block_that_a_page_break_splits_has_a_fragment_on_every_page() {
    let result = layout(&format!(r#"<h1>Heading</h1><p id="p" data-line="2">{}</p><p data-line="4">After.</p>"#, long_paragraph()));
    let found = result.query("[data-line]", &options(&[], false)).unwrap();
    let fragments = found[0]["fragments"].as_array().unwrap();
    assert!(fragments.len() >= 5, "a long paragraph is split over several pages: {fragments:?}");
    for (index, fragment) in fragments.iter().enumerate() {
        assert_eq!(fragment["kind"], "box");
        assert_eq!(fragment["page"].as_u64(), Some(index as u64), "one fragment per page, in order");
        assert_eq!(fragment["continuation"], index > 0);
    }
    // the next element starts where the paragraph ended
    let last = fragments.last().unwrap();
    let after = &found[1]["fragments"][0];
    assert_eq!(after["page"], last["page"]);
    assert!(number(after, "y") >= number(last, "y") + number(last, "height") - 0.5);
    // and the lookup by `id` gives the first fragment only
    let (boxes, _) = result.boxes(&["p".to_string()]);
    assert_eq!(boxes["p"]["page"], 0);
}

#[test]
fn lines_are_returned_on_request() {
    let result = layout(&format!(r#"<p data-line="0">{}</p>"#, long_paragraph()));
    let found = result.query("p", &options(&[], true)).unwrap();
    let lines = found[0]["lines"].as_array().unwrap();
    assert!(lines.len() > 20, "{} lines", lines.len());
    let first = &lines[0];
    let second = &lines[1];
    assert!(number(second, "y") > number(first, "y"));
    assert!(number(first, "height") > 0.0 && number(first, "width") > 0.0);
}

#[test]
fn only_elements_with_a_box_of_their_own_have_fragments() {
    let result = layout(
        r#"<p>See <span data-line="1" style="display: inline-block; width: 30px">this</span>, <em data-line="2" style="background: #eee">that</em> text</p><div data-line="3" style="display: none">hidden</div>"#,
    );
    let found = result.query("[data-line]", &options(&[], false)).unwrap();
    // an atomic inline (an inline-block, an image) is a box in the line ...
    assert_eq!(found[0]["tag"], "span");
    assert_eq!(found[0]["fragments"][0]["kind"], "box");
    assert_eq!(number(&found[0]["fragments"][0], "width"), 30.0);
    // ... a plain inline element is only text of its paragraph, even with a background, and has no box
    assert_eq!(found[1]["tag"], "em");
    assert_eq!(found[1]["fragments"], serde_json::json!([]));
    // nor has an element that is not displayed
    assert_eq!(found[2]["tag"], "div");
    assert_eq!(found[2]["fragments"], serde_json::json!([]));
}

#[test]
fn selectors_are_the_ones_of_a_style_sheet_and_bad_ones_are_an_error() {
    let result = layout(r#"<div class="a"><p>1</p><p class="b">2</p></div><p>3</p>"#);
    let count = |selector: &str| result.query(selector, &options(&[], false)).unwrap().len();
    assert_eq!(count("p"), 3);
    assert_eq!(count(".a > p"), 2);
    assert_eq!(count("p.b, div.a"), 2);
    assert_eq!(count("p:not(.b)"), 2);
    assert_eq!(count(".nothing"), 0);
    for bad in ["", "p[", "p::before", "p >"] {
        let error = result.query(bad, &options(&[], false)).unwrap_err();
        assert_eq!(error.code(), "bad_request", "{bad:?}");
    }
}

#[test]
fn the_layout_can_be_queried_before_and_after_its_pages_are_collected() {
    let mut result = layout(&format!(r#"<h1 data-line="0">T</h1><p data-line="2">{}</p>"#, long_paragraph()));
    let before = result.query("[data-line]", &options(&["data-line"], true)).unwrap();
    assert!(result.pages().is_none());
    let pages = result.print_pages().pages.len();
    assert!(pages >= 5);
    assert_eq!(result.pages().unwrap().pages.len(), pages);
    // asking again gives the same pages, not a second (and emptied) collection
    assert_eq!(result.print_pages().pages.len(), pages);
    let after = result.query("[data-line]", &options(&["data-line"], true)).unwrap();
    assert_eq!(before, after);
    // the pages still hold their text
    assert!(result.pages().unwrap().pages.iter().all(|page| page.display_list.items().next().is_some()));
}

#[test]
fn writing_the_pdf_leaves_the_pages_and_the_layout_as_they_were() {
    use umbruch::engine::RenderOptions;
    let mut result = layout(&format!(r#"<p data-line="0">{}</p>"#, long_paragraph()));
    // (without compression, the length does not depend on the date)
    let render_options = RenderOptions { no_compression: true, ..Default::default() };
    let count = result.print_pages().pages.len();
    let items = |result: &umbruch::engine::LayoutResult| -> Vec<usize> {
        result.pages().unwrap().pages.iter().map(|page| page.display_list.items().len()).collect()
    };
    let before = items(&result);
    let (mut first, mut second) = (Vec::new(), Vec::new());
    assert_eq!(result.write_pdf(&render_options, &mut first).unwrap().0, count);
    assert!(first.starts_with(b"%PDF-"));
    // the same pages can be written again, and give the same file
    assert_eq!(result.write_pdf(&render_options, &mut second).unwrap().0, count);
    assert_eq!(first.len(), second.len());
    assert_eq!(before, items(&result));
    assert_eq!(result.query("p", &options(&["data-line"], false)).unwrap().len(), 1);
}
