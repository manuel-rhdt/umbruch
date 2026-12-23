//! Tests for list markers, expressed against the layout dump.

use crate::common;

use serde_json::Value;

fn dump(name: &str, html: &str) -> Value {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("{}.html", name));
    std::fs::write(&input, html).unwrap();
    std::fs::create_dir_all(crate::common::pdf_dir()).unwrap();
    let output = common::umbruch()
        .unwrap()
        .arg("--dump-layout")
        .arg("-")
        .arg(&input)
        .arg(crate::common::pdf_dir().join(format!("lists__{}.pdf", name)))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn find<'a>(node: &'a Value, id: &str) -> Option<&'a Value> {
    if node["id"] == id {
        return Some(node);
    }
    node["children"]
        .as_array()?
        .iter()
        .find_map(|child| find(child, id))
}

fn y(dump: &Value, id: &str) -> f64 {
    find(&dump["document"], id).unwrap()["border_box"]["y"]
        .as_f64()
        .unwrap()
}

fn x(dump: &Value, id: &str) -> f64 {
    find(&dump["document"], id).unwrap()["border_box"]["x"]
        .as_f64()
        .unwrap()
}

/// The number of text runs (paragraphs) in the dump.
fn runs(dump: &Value) -> usize {
    dump["paint"]["text"].as_array().unwrap().len()
}

#[test]
fn list_items_are_stacked_blocks() {
    let dump = dump(
        "stacked",
        r#"<style>body { margin: 0 }</style><ul id="l" style="margin: 0"><li id="a">a</li><li id="b">b</li></ul>"#,
    );
    assert!(y(&dump, "b") > y(&dump, "a"));
    assert_eq!(x(&dump, "a"), x(&dump, "b"));
}

#[test]
fn list_is_indented() {
    let dump = dump(
        "indent",
        r#"<style>body { margin: 0 }</style><ul id="l" style="margin: 0"><li id="a">a</li></ul>"#,
    );
    assert_eq!(x(&dump, "a") - x(&dump, "l"), 40.0);
}

#[test]
fn every_item_gets_a_marker_unless_none() {
    let with = dump("markers", r#"<ol><li>a</li><li>b</li><li>c</li></ol>"#);
    let without = dump(
        "no_markers",
        r#"<ol style="list-style-type: none"><li>a</li><li>b</li><li>c</li></ol>"#,
    );
    assert_eq!(runs(&with), runs(&without) + 3);
}

#[test]
fn ordered_list_numbers_its_items() {
    use std::collections::HashSet;
    let dump = dump("numbers", r#"<ol><li>a</li><li>b</li></ol>"#);
    // different digits are different glyphs
    let glyphs: HashSet<String> = dump["paint"]["text"]
        .as_array()
        .unwrap()
        .iter()
        .map(|run| run["ops"].to_string())
        .collect();
    assert_eq!(glyphs.len(), 4, "{:?}", glyphs);
}

/// The glyph runs of the list markers of the only list in the document, in document order.
fn markers(dump: &Value) -> Vec<String> {
    let items = find(&dump["document"], "l").unwrap()["children"]
        .as_array()
        .unwrap();
    let left = items[0]["border_box"]["x"].as_f64().unwrap();
    let mut runs: Vec<(f64, f64, String)> = dump["paint"]["text"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|run| run["x"].as_f64().unwrap() < left)
        .map(|run| {
            // what is drawn, without the marked content of the structure tree, whose node
            // numbers depend on the position of the item
            let ops: Vec<&Value> = run["ops"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|op| !matches!(op["op"].as_str(), Some("tag" | "end_marked_content")))
                .collect();
            (
                run["y"].as_f64().unwrap(),
                run["x"].as_f64().unwrap(),
                serde_json::to_string(&ops).unwrap(),
            )
        })
        .collect();
    runs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    runs.into_iter().map(|(_, _, ops)| ops).collect()
}

#[test]
fn ordered_list_honours_the_start_attribute() {
    let started = dump(
        "ol_start",
        r#"<style>body { margin: 0 }</style><ol id="l" start="5"><li>a</li><li>b</li></ol>"#,
    );
    let plain = dump(
        "ol_plain6",
        r#"<style>body { margin: 0 }</style><ol id="l"><li>a</li><li>b</li><li>c</li><li>d</li><li>e</li><li>f</li></ol>"#,
    );
    // `start="5"` numbers like the fifth and sixth item of a list that starts at one
    assert_eq!(markers(&started), markers(&plain)[4..6]);
}

#[test]
fn list_item_value_restarts_the_numbering() {
    let restarted = dump(
        "li_value",
        r#"<style>body { margin: 0 }</style><ol id="l"><li>a</li><li value="9">b</li><li>c</li></ol>"#,
    );
    let plain = dump(
        "ol_plain10",
        r#"<style>body { margin: 0 }</style><ol id="l"><li>a</li><li>b</li><li>c</li><li>d</li><li>e</li><li>f</li><li>g</li><li>h</li><li>i</li><li>j</li></ol>"#,
    );
    let plain = markers(&plain);
    assert_eq!(
        markers(&restarted),
        vec![plain[0].clone(), plain[8].clone(), plain[9].clone()]
    );
}

/// The `list-style` shorthand sets the marker type like `list-style-type`, with a position that
/// is the initial one. (The inside markers are tested with the generated content.)
#[test]
fn the_list_style_shorthand_sets_the_marker_type() {
    let items = r#"<li>a</li><li>b</li><li>c</li>"#;
    let none = dump("shorthand_none", &format!(r#"<ul style="list-style: none">{items}</ul>"#));
    let without = dump("shorthand_longhand_none", &format!(r#"<ul style="list-style-type: none">{items}</ul>"#));
    assert_eq!(runs(&none), runs(&without));
    // markers are there when it is not `none`
    let with = dump("shorthand_disc", &format!(r#"<ul style="list-style: disc">{items}</ul>"#));
    assert_eq!(runs(&with), runs(&none) + 3);
    // in any order, with a position
    let decimal = dump("shorthand_decimal", &format!(r#"<ol id="l" style="list-style: outside decimal">{items}</ol>"#));
    let longhand = dump("shorthand_decimal_longhand", &format!(r#"<ol id="l" style="list-style-type: decimal">{items}</ol>"#));
    assert_eq!(markers(&decimal), markers(&longhand));
    assert_eq!(markers(&decimal).len(), 3);
}

#[test]
fn the_markers_of_right_to_left_lists_are_at_the_right() {
    let dump = dump(
        "rtl_markers",
        r#"<style>body { margin: 0 }</style><ol id="l" dir="rtl"><li id="a">text</li></ol><ul dir="rtl" style="list-style-type: circle"><li>text</li></ul>"#,
    );
    let list = &find(&dump["document"], "l").unwrap()["border_box"];
    let item = &find(&dump["document"], "a").unwrap()["border_box"];
    let right = |b: &Value| b["x"].as_f64().unwrap() + b["width"].as_f64().unwrap();
    // the room for the markers is at the right too
    assert_eq!(x(&dump, "a"), x(&dump, "l"));
    assert_eq!(right(list) - right(item), 40.0);
    let outside = |at: &Value| at.as_f64().unwrap() > right(item);
    let marker = dump["paint"]["text"].as_array().unwrap().iter().filter(|text| outside(&text["x"])).count();
    assert_eq!(marker, 1);
    // the circle is drawn, not set
    let circle = dump["paint"]["lines"].as_array().unwrap();
    assert!(!circle.is_empty() && circle.iter().all(|line| outside(&line["from"][0])));
}

#[test]
fn an_inside_marker_does_not_mix_with_the_text_of_the_item() {
    // "אב1" and "text" in a right-to-left item: without isolation the number joins the text
    let pieces = |name: &str, html: &str| -> Vec<String> {
        dump(name, html)["paint"]["text"][0]["pieces"]
            .as_array()
            .unwrap()
            .iter()
            .map(|piece| piece["text"].as_str().unwrap().to_owned())
            .filter(|text| text.chars().any(char::is_alphanumeric))
            .collect()
    };
    let marker = pieces(
        "inside_marker_bidi",
        r#"<ul dir="rtl" style="list-style: inside '\5d0\5d1 1'"><li>text</li></ul>"#,
    );
    // from left to right
    assert_eq!(marker, ["text", "1", "\u{5d0}\u{5d1}"]);
    // also with a style of its own, unless that says otherwise
    let item = r#"<ul dir="rtl" style="list-style: inside '\5d0\5d1 1'"><li>text</li></ul>"#;
    let styled = pieces("inside_marker_bidi_styled", &format!("<style>::marker {{ color: red }}</style>{item}"));
    assert_eq!(styled, marker);
    let mixed = pieces("inside_marker_bidi_normal", &format!("<style>::marker {{ unicode-bidi: normal }}</style>{item}"));
    assert_eq!(mixed, ["1", "text", "\u{5d0}\u{5d1}"]);
}

#[test]
fn the_descriptions_of_a_right_to_left_list_are_indented_at_the_right() {
    let dump = dump(
        "rtl_descriptions",
        r#"<style>body { margin: 0 }</style><dl id="l" dir="rtl"><dt>term</dt><dd id="d">text</dd></dl>"#,
    );
    let width = |id: &str| find(&dump["document"], id).unwrap()["border_box"]["width"].as_f64().unwrap();
    assert_eq!(x(&dump, "d"), x(&dump, "l"));
    assert_eq!(width("l") - width("d"), 40.0);
}
