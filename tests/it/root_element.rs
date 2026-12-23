//! The box of the root element in the page: its margins and its width.

use crate::common;
use serde_json::Value;

/// The layout of `body` on pages of 400px by 300px without margins.
fn layout(name: &str, style: &str, body: &str) -> Value {
    let dir = common::tmp_dir(module_path!());
    let input = dir.join(format!("root_element__{name}.html"));
    let dump = dir.join(format!("root_element__{name}.json"));
    let html = format!(
        "<!DOCTYPE html><style>@page {{ size: 400px 300px; margin: 0 }} body {{ margin: 0 }} {style}</style><body>{body}</body>"
    );
    std::fs::write(&input, html).unwrap();
    let out = common::umbruch()
        .unwrap()
        .arg("--dump-layout")
        .arg(&dump)
        .arg(&input)
        .arg(input.with_extension("pdf"))
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{log}");
    assert!(!log.contains("the paginator counted"), "{log}");
    serde_json::from_str(&std::fs::read_to_string(dump).unwrap()).unwrap()
}

fn find<'a>(node: &'a Value, matches: &dyn Fn(&Value) -> bool) -> Option<&'a Value> {
    if matches(node) {
        return Some(node);
    }
    node["children"].as_array()?.iter().find_map(|child| find(child, matches))
}

/// The page, and the x, y and width of the border box of the element with an `id`, or of `html`.
fn place(dump: &Value, id: &str) -> (u64, [f64; 3]) {
    let node = find(&dump["document"], &|node| node["id"] == id || (id == "html" && node["tag"] == "html"))
        .unwrap_or_else(|| panic!("no {id}"));
    let of = |key: &str| (node["border_box"][key].as_f64().unwrap() * 10.0).round() / 10.0;
    (node["page"].as_u64().unwrap(), [of("x"), of("y"), of("width")])
}

const BOX: &str = r#"<div id="d" style="height: 20px"></div>"#;

#[test]
fn the_margin_of_the_root_moves_its_content() {
    for (name, style, html, content) in [
        ("all", "html { margin: 10px }", [10.0, 10.0, 380.0], [10.0, 10.0, 380.0]),
        ("sides", "html { margin: 10px 20px 30px 40px }", [40.0, 10.0, 340.0], [40.0, 10.0, 340.0]),
        ("percent", "html { margin: 10% }", [40.0, 40.0, 320.0], [40.0, 40.0, 320.0]),
        ("negative", "html { margin: -5px 0 0 -7px }", [-7.0, -5.0, 407.0], [-7.0, -5.0, 407.0]),
        // the margins of the body do not collapse with it
        ("body", "html { margin: 10px } body { margin: 15px }", [10.0, 10.0, 380.0], [25.0, 25.0, 350.0]),
        ("relative", "html { margin: 10px; position: relative; left: 5px; top: 7px }", [15.0, 17.0, 380.0], [15.0, 17.0, 380.0]),
        ("vertical", "html { margin: 10px 20px 30px 40px; writing-mode: vertical-lr } #d { width: 50px }", [40.0, 10.0, 340.0], [40.0, 10.0, 50.0]),
    ] {
        let dump = layout(name, style, BOX);
        assert_eq!(place(&dump, "html"), (0, html), "{name}");
        assert_eq!(place(&dump, "d"), (0, content), "{name}");
    }
}

#[test]
fn the_root_has_the_width_and_the_auto_margins_of_a_block() {
    for (name, style, html) in [
        ("centered", "html { width: 200px; margin: 0 auto }", [100.0, 0.0, 200.0]),
        ("end", "html { width: 200px; margin-left: auto }", [200.0, 0.0, 200.0]),
        ("max", "html { max-width: 200px; margin: 12px auto }", [100.0, 12.0, 200.0]),
        ("max_padding", "html { max-width: 200px; padding: 9px; margin: auto }", [91.0, 0.0, 218.0]),
        ("max_border_box", "html { max-width: 200px; padding: 9px; margin: auto; box-sizing: border-box }", [100.0, 0.0, 200.0]),
        // `auto` margins are zero if the root is wider than the page
        ("min", "html { min-width: 500px; margin: 10px auto }", [0.0, 10.0, 500.0]),
        ("rtl", "html { width: 200px; margin: 10px; direction: rtl }", [190.0, 10.0, 200.0]),
        ("flex", "html { display: flex; margin: 10px }", [10.0, 10.0, 380.0]),
        ("grid", "html { display: grid; max-width: 200px; margin: 0 auto }", [100.0, 0.0, 200.0]),
        ("table", "html { display: table; margin: 10px auto } #d { width: 90px }", [155.0, 10.0, 90.0]),
    ] {
        assert_eq!(place(&layout(name, style, BOX), "html"), (0, html), "{name}");
    }
}

/// The initial containing block is the page area, and not the box of the root.
#[test]
fn the_margin_of_the_root_does_not_move_what_is_positioned_in_the_page() {
    let positioned = |style: &str| format!(r#"<div style="margin-left: 30px"><div id="d" style="width: 20px; height: 20px; {style}"></div></div>"#);
    for (name, html, style, expected) in [
        ("corner", "margin: 10px", "position: absolute; left: 0; top: 0", [0.0, 0.0, 20.0]),
        ("fixed", "margin: 10px", "position: fixed; left: 0; top: 0", [0.0, 0.0, 20.0]),
        ("other_corner", "margin: 10px", "position: absolute; right: 0; bottom: 0", [380.0, 280.0, 20.0]),
        ("centered_root", "margin: 10px auto; width: 200px", "position: absolute; right: 0; top: 0", [380.0, 0.0, 20.0]),
        // the static position is the one in the root
        ("static", "margin: 10px", "position: absolute", [40.0, 10.0, 20.0]),
        ("static_x", "margin: 10px auto; max-width: 200px", "position: absolute; top: 0", [130.0, 0.0, 20.0]),
        // the root is the containing block
        ("in_root", "margin: 10px; position: relative", "position: absolute; left: 0; top: 0", [10.0, 10.0, 20.0]),
    ] {
        let dump = layout(&format!("positioned_{name}"), &format!("html {{ {html} }}"), &positioned(style));
        assert_eq!(place(&dump, "d"), (0, expected), "{name}");
    }
}

#[test]
fn the_top_margin_of_the_root_takes_room_on_the_first_page_only() {
    let boxes: String = (0..8).map(|n| format!(r#"<div id="b{n}" style="height: 50px"></div>"#)).collect();
    // 50px and five boxes are as high as the page, and the bottom margin needs no room
    let dump = layout("fits", "html { margin: 50px 0 40px 10px }", &boxes);
    assert_eq!(place(&dump, "b4"), (0, [10.0, 250.0, 390.0]));
    assert_eq!(place(&dump, "b5"), (1, [10.0, 0.0, 390.0]));
    let dump = layout("does_not_fit", "html { margin: 51px 0 0 10px }", &boxes);
    assert_eq!(place(&dump, "b3"), (0, [10.0, 201.0, 390.0]));
    assert_eq!(place(&dump, "b4"), (1, [10.0, 0.0, 390.0]));
    // the root is centered on every page
    let dump = layout("page_widths", "@page :left { margin-left: 40px } html { max-width: 200px; margin: 50px auto 0 }", &boxes);
    assert_eq!(place(&dump, "b0"), (0, [100.0, 50.0, 200.0]));
    assert_eq!(place(&dump, "b5"), (1, [120.0, 0.0, 200.0]));
}
