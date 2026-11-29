//! Flexbox and grid layout.

use crate::common;

use serde_json::Value;
use std::process::Output;

fn run(name: &str, html: &str, args: &[&str]) -> Output {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("flex_grid__{}.html", name));
    std::fs::write(&input, html).unwrap();
    std::fs::create_dir_all(crate::common::pdf_dir()).unwrap();
    common::umbruch()
        .unwrap()
        .args(args)
        .arg(&input)
        .arg(
            crate::common::pdf_dir()
                .join(format!("flex_grid__{}.pdf", name)),
        )
        .output()
        .unwrap()
}

fn check_layout(name: &str, html: &str) {
    let output = run(name, html, &["--check-layout"]);
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn dump(name: &str, html: &str) -> Value {
    let output = run(name, html, &["--dump-layout", "-"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

/// The element with the given id in the document tree of a layout dump.
fn element<'a>(node: &'a Value, id: &str) -> Option<&'a Value> {
    if node["id"] == id {
        return Some(node);
    }
    node["children"]
        .as_array()?
        .iter()
        .find_map(|child| element(child, id))
}

fn page_of(dump: &Value, id: &str) -> u64 {
    element(&dump["document"], id).unwrap_or_else(|| panic!("no element #{}", id))["page"]
        .as_u64()
        .unwrap()
}

// `data-offset-*` are relative to the offset parent, which is the body here.
#[test]
fn flex_row() {
    check_layout(
        "flex_row",
        r#"<!DOCTYPE html>
<style>
  body { margin: 0; }
  #row { display: flex; width: 300px; }
  #row div { height: 20px; }
  #a { width: 50px; }
  #b { flex-grow: 1; }
  #c { flex: 2; }
</style>
<div id="row" data-expected-height="20">
  <div id="a" data-offset-x="0" data-expected-width="50"></div>
  <div id="b" data-offset-x="50" data-expected-width="83.33"></div>
  <div id="c" data-offset-x="133.33" data-expected-width="166.67"></div>
</div>"#,
    );
}

#[test]
fn flex_column_with_gap() {
    check_layout(
        "flex_column",
        r#"<!DOCTYPE html>
<style>
  body { margin: 0; }
  #col { display: flex; flex-direction: column; width: 100px; gap: 10px; }
  #col div { height: 30px; }
</style>
<div id="col" data-expected-height="110">
  <div data-expected-width="100" data-offset-y="0"></div>
  <div data-offset-y="40"></div>
  <div data-offset-y="80"></div>
</div>"#,
    );
}

#[test]
fn flex_alignment() {
    check_layout(
        "flex_alignment",
        r#"<!DOCTYPE html>
<style>
  body { margin: 0; }
  #center { display: flex; justify-content: center; align-items: center; width: 200px; height: 100px; }
  #center div { width: 40px; height: 20px; }
  #end { display: flex; justify-content: space-between; width: 200px; }
  #end div { width: 40px; height: 20px; }
</style>
<div id="center">
  <div data-offset-x="80" data-offset-y="40"></div>
</div>
<div id="end">
  <div data-offset-x="0" data-offset-y="100"></div>
  <div data-offset-x="160" data-offset-y="100"></div>
</div>"#,
    );
}

#[test]
fn inline_children_of_a_flex_container_are_items() {
    check_layout(
        "flex_inline_items",
        r#"<!DOCTYPE html>
<style>
  body { margin: 0; }
  #row { display: flex; width: 300px; }
  span { width: 100px; height: 10px; }
</style>
<div id="row">
  <span data-offset-x="0" data-expected-width="100" data-expected-height="10"></span>
  <span data-offset-x="100" data-expected-width="100"></span>
</div>"#,
    );
}

#[test]
fn text_in_a_flex_container() {
    // The text becomes an anonymous flex item; it must not take over the padding of the
    // container.
    check_layout(
        "flex_text",
        r#"<!DOCTYPE html>
<style>
  body { margin: 0; }
  #row { display: flex; padding: 10px; width: 300px; }
  #item { width: 50px; height: 10px; }
</style>
<div id="row">text<div id="item" data-offset-y="10"></div></div>"#,
    );
}

#[test]
fn grid_tracks_and_placement() {
    check_layout(
        "grid",
        r#"<!DOCTYPE html>
<style>
  body { margin: 0; }
  #grid { display: grid; grid-template-columns: 100px 1fr 2fr; column-gap: 10px; row-gap: 5px; width: 400px; }
  #grid div { height: 25px; }
  #span { grid-column: 1 / 3; }
  #second-row { grid-row: 3; grid-column: span 3; }
</style>
<div id="grid" data-expected-height="85">
  <div data-offset-x="0" data-expected-width="100"></div>
  <div data-offset-x="110" data-expected-width="93.33"></div>
  <div data-offset-x="213.33" data-expected-width="186.67"></div>
  <div id="span" data-offset-x="0" data-offset-y="30" data-expected-width="203.33"></div>
  <div id="second-row" data-offset-x="0" data-offset-y="60" data-expected-width="400"></div>
</div>"#,
    );
}

/// `grid-area` is `<row-start> / <column-start> / <row-end> / <column-end>`; what is left out is
/// `auto`.
#[test]
fn grid_area_shorthand() {
    check_layout(
        "grid_area",
        r#"<!DOCTYPE html>
<style>
  body { margin: 0; }
  #grid { display: grid; grid-template-columns: 20px 30px 40px; grid-template-rows: 10px 15px 25px; }
  #grid div { background: green; }
</style>
<div id="grid">
  <div style="grid-area: 2 / 2 / 4 / 4" data-offset-x="20" data-offset-y="10" data-expected-width="70" data-expected-height="40"></div>
  <div style="grid-area: 1 / 3" data-offset-x="50" data-offset-y="0" data-expected-width="40" data-expected-height="10"></div>
  <div style="grid-area: 3" data-offset-x="0" data-offset-y="25" data-expected-height="25"></div>
</div>"#,
    );
}

/// A flex container with one line that does not fit on the rest of a page is moved to the next
/// page as a whole, with all of its items.
#[test]
fn flex_container_is_not_broken_across_pages() {
    let dump = dump(
        "flex_page_break",
        r#"<!DOCTYPE html>
<style>
  body { margin: 0; }
  #filler { height: 850px; }
  #row { display: flex; width: 200px; }
  #row div { width: 50px; height: 200px; }
</style>
<div id="filler"></div>
<div id="row"><div id="a"></div><div id="b"></div><div id="c"></div><div id="d"></div></div>"#,
    );
    assert_eq!(page_of(&dump, "filler"), 0);
    for id in ["row", "a", "b", "c", "d"] {
        assert_eq!(
            page_of(&dump, id),
            1,
            "#{} should be on the second page",
            id
        );
    }
}

/// A flex container with several lines is split between them.
#[test]
fn flex_container_with_lines_is_split_between_them() {
    let dump = dump(
        "flex_lines_split",
        r#"<!DOCTYPE html>
<style>
  body { margin: 0; }
  #filler { height: 850px; }
  #row { display: flex; flex-wrap: wrap; width: 200px; }
  #row div { width: 100px; height: 200px; }
</style>
<div id="filler"></div>
<div id="row"><div id="a"></div><div id="b"></div><div id="c"></div><div id="d"></div></div>"#,
    );
    assert_eq!(page_of(&dump, "a"), page_of(&dump, "b"));
    assert_eq!(page_of(&dump, "c"), page_of(&dump, "d"));
}

/// A flex container that is taller than a page cannot be kept on one page. It must still be
/// laid out.
#[test]
fn flex_container_taller_than_a_page() {
    let dump = dump(
        "flex_tall",
        r#"<!DOCTYPE html>
<style>
  body { margin: 0; }
  #col { display: flex; flex-direction: column; }
  #col div { height: 400px; }
</style>
<div id="col"><div id="a"></div><div id="b"></div><div id="c"></div></div>"#,
    );
    assert!(element(&dump["document"], "c").is_some());
}

#[test]
fn grid_tracks_with_repeat() {
    check_layout(
        "grid_repeat",
        r#"<!doctype html><div style="display:grid;width:300px;grid-template-columns:repeat(3,1fr)">
        <div data-expected-width="100">a</div><div data-expected-width="100">b</div>
        <div data-expected-width="100" data-expected-height="20" style="height:20px">c</div></div>
        <div style="display:grid;width:400px;grid-template-columns:repeat(2,50px 100px) 1fr">
        <div data-expected-width="50">a</div><div data-expected-width="100">b</div>
        <div data-expected-width="50">c</div><div data-expected-width="100">d</div>
        <div data-expected-width="100">e</div></div>"#,
    );
}

#[test]
fn grid_tracks_with_minmax() {
    check_layout(
        "grid_minmax",
        r#"<!doctype html><div style="display:grid;width:300px;grid-template-columns:minmax(100px,1fr) 50px;grid-auto-rows:minmax(40px,auto)">
        <div data-expected-width="250" data-expected-height="40">a</div><div data-expected-width="50">b</div>
        <div data-expected-height="60" style="height:60px">c</div></div>
        <div style="display:grid;width:300px;grid-template-columns:fit-content(40px) 1fr">
        <div data-expected-width="40">a very long text</div><div data-expected-width="260">b</div></div>"#,
    );
}

#[test]
fn grid_tracks_that_repeat_to_fill_the_container() {
    check_layout(
        "grid_auto_fill",
        r#"<!doctype html><div style="display:grid;width:400px;grid-template-columns:repeat(auto-fill,minmax(100px,1fr))">
        <div data-expected-width="100">1</div><div data-expected-width="100">2</div>
        <div data-expected-width="100">3</div><div data-expected-width="100">4</div>
        <div data-expected-width="100" data-expected-y="20" style="height:20px">5</div></div>"#,
    );
}

#[test]
fn an_invalid_track_list_is_dropped() {
    // `repeat(0, ...)` and a flexible minimum are not valid: one column of the whole width
    check_layout(
        "grid_invalid",
        r#"<!doctype html><div style="display:grid;width:300px;grid-template-columns:repeat(0,1fr)">
        <div data-expected-width="300">a</div></div>
        <div style="display:grid;width:300px;grid-template-columns:minmax(1fr,2fr)">
        <div data-expected-width="300">a</div></div>"#,
    );
}

/// Text that is a direct child of a flex container is an (anonymous) item: it is centred like the
/// same text in a `<span>`.
#[test]
fn bare_text_in_a_flex_container_is_aligned_like_an_item() {
    let dir = crate::common::tmp_dir(module_path!());
    let origin = |name: &str, content: &str| {
        let input = dir.join(format!("flex_text__{name}.html"));
        std::fs::write(
            &input,
            format!(
                "<style>body{{margin:0}}div{{display:flex;justify-content:center;align-items:center;width:200px;height:60px}}</style><div>{content}</div>"
            ),
        )
        .unwrap();
        let output = common::umbruch()
            .unwrap()
            .arg("--dump-layout")
            .arg("-")
            .arg(&input)
            .arg(dir.join(format!("flex_text__{name}.pdf")))
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let dump: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let text = &dump["paint"]["text"][0];
        (text["x"].as_f64().unwrap(), text["y"].as_f64().unwrap())
    };
    let (bare_x, bare_y) = origin("bare", "7");
    let (span_x, span_y) = origin("span", "<span>7</span>");
    assert!((bare_x - span_x).abs() < 0.01 && (bare_y - span_y).abs() < 0.01, "{bare_x},{bare_y} vs {span_x},{span_y}");
    assert!(bare_x > 50.0, "not centred: {bare_x}");
}
