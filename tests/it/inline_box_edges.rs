//! The margin, the border and the padding at the ends of an inline box take room on the line.

use crate::common;

fn check_layout(name: &str, html: &str) {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("inline_box_edges__{name}.html"));
    std::fs::write(&input, html).unwrap();
    let output = common::umbruch()
        .unwrap()
        .arg(format!("--font-dir={}", common::wpt_fonts().display()))
        .arg("--check-layout")
        .arg(&input)
        .arg(dir.join(format!("inline_box_edges__{name}.pdf")))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn horizontal_edges_widen_the_line() {
    // Ahem: every character is 10 pixels wide
    check_layout(
        "widths",
        r#"<!DOCTYPE html>
<style>
  body { margin: 0; font: 10px Ahem }
  div { display: inline-block }
  span { padding: 0 3px; margin: 0 4px 0 5px; border: solid 2px }
</style>
<div data-expected-width="60">abcdef</div><br>
<div data-expected-width="79">ab<span>cd</span>ef</div><br>
<div data-expected-width="80">ab<span style="padding: 0; border: 0; margin: 0 10px">cd</span>ef</div>"#,
    );
}

#[test]
fn the_edges_of_nested_boxes_add_up() {
    check_layout(
        "nested",
        r#"<!DOCTYPE html>
<style>body { margin: 0; font: 10px Ahem } div { display: inline-block }</style>
<div data-expected-width="50">a<span style="padding: 0 5px"><span style="padding: 0 5px">b</span></span>c</div>"#,
    );
}

#[test]
fn an_inline_box_that_wraps_has_edges_at_its_ends_only() {
    // "ab cd" wraps after "ab ": the padding is in front of "ab" and behind "cd"
    check_layout(
        "wrap",
        r#"<!DOCTYPE html>
<style>body { margin: 0; font: 10px Ahem } span { padding: 0 10px }</style>
<div style="width: 50px" data-expected-height="20"><span>ab cd</span></div>"#,
    );
}

/// The middles of the red (right) and the blue (left) borders that are painted for `body`, as
/// `(left, right)` in the order of the document.
fn side_borders(name: &str, body: &str) -> Vec<(f64, f64)> {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("inline_box_edges__{name}.html"));
    let html = format!(
        "<!DOCTYPE html><meta charset=utf-8><style>@page {{ size: 400px 600px; margin: 0 }} \
         body {{ margin: 0; font: 20px 'DejaVu Sans' }} \
         span {{ border: solid red; border-width: 0 4px 0 2px; border-left-color: blue }}</style>{body}"
    );
    std::fs::write(&input, html).unwrap();
    let output = common::umbruch()
        .unwrap()
        .args(["--no-system-fonts", "--dump-layout", "-"])
        .arg(&input)
        .arg(dir.join(format!("inline_box_edges__{name}.pdf")))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let dump: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let mut borders: Vec<(f64, f64, bool)> = dump["paint"]["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| {
            let is_left = line["color"][2] == 255;
            (line["from"][1].as_f64().unwrap(), line["from"][0].as_f64().unwrap(), is_left)
        })
        .collect();
    borders.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(borders.len() % 2, 0);
    borders
        .chunks(2)
        .map(|pair| {
            let x = |left: bool| pair.iter().find(|border| border.2 == left).expect("a border of each side").1;
            (x(true), x(false))
        })
        .collect()
}

#[test]
fn the_borders_are_at_the_sides_of_the_box_whatever_the_direction_of_its_text() {
    // in every pair, the content of the box is as wide in both paragraphs, and what differs is
    // whether the text runs along the paragraph and the box or against them
    for (name, hebrew, latin) in [
        ("left_to_right", "<p>ab <span>שלום</span> cd</p>", "<p>ab <span><bdo dir=ltr>שלום</bdo></span> cd</p>"),
        ("right_to_left", "<p dir=rtl>אב <span>word</span> גד</p>", "<p dir=rtl>אב <span><bdo dir=rtl>word</bdo></span> גד</p>"),
        ("mixed", "<p>ab <span>one שלום</span> cd</p>", "<p>ab <span><bdo dir=ltr>one שלום</bdo></span> cd</p>"),
    ] {
        let borders = side_borders(name, &format!("{hebrew}{latin}"));
        assert_eq!(borders.len(), 2, "{name}");
        for (left, right) in &borders {
            assert!(right - left > 20.0, "{name}: {borders:?}");
        }
        assert!((borders[0].0 - borders[1].0).abs() < 0.1 && (borders[0].1 - borders[1].1).abs() < 0.1, "{name}: {borders:?}");
    }
}

#[test]
fn a_right_to_left_box_of_left_to_right_text_has_its_borders_at_its_sides() {
    // (no character of the paragraph is right-to-left)
    let borders = side_borders("rtl_box", "<p>ab <span style='direction: rtl'>word</span> cd</p><p>ab <span>word</span> cd</p>");
    assert_eq!(borders[0], (borders[1].0, borders[1].1));
}
