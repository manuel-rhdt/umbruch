//! `text-spacing-trim` (CSS Text 4): the blank half of fullwidth punctuation is trimmed with the
//! `halt` feature of the font. The font (`tests/data/fonts/make_halt_font.py`) has square glyphs
//! of one em, and trims half an em of `「` (at the left), `」` and `。` (at the right) with `halt`;
//! in a line of 10px that is 5px.

use crate::common;

use serde_json::Value;

fn dump(name: &str, css: &str, body: &str) -> Value {
    // (a directory for each test: they copy the font in parallel)
    let dir = crate::common::tmp_dir(module_path!()).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/fonts/HaltTest.ttf"),
        dir.join("HaltTest.ttf"),
    )
    .unwrap();
    let input = dir.join(format!("trim_{name}.html"));
    std::fs::write(
        &input,
        format!(
            "<style>@font-face {{ font-family: H; src: url(HaltTest.ttf) }} \
             @page {{ size: 400px 300px; margin: 20px }} \
             body {{ margin: 0; font: 10px/12px H }} p {{ margin: 0 0 12px; width: 105px; {css} }}</style>{body}"
        ),
    )
    .unwrap();
    let output = common::umbruch()
        .unwrap()
        .arg("--dump-layout")
        .arg("-")
        .arg(&input)
        .arg(dir.join(format!("trim_{name}.pdf")))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    serde_json::from_slice(&output.stdout).unwrap()
}

/// The text of the lines of paragraph number `paragraph`.
fn lines(dump: &Value, paragraph: usize) -> Vec<String> {
    dump["paint"]["text"][paragraph]["pieces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|piece| piece["text"].as_str().unwrap().to_owned())
        .collect()
}

/// How far the lines that do not start where the box does are moved (to the left with a
/// negative number) by what is trimmed or hangs at their start, as moves of their own that do not
/// go to the next line.
fn shifts(dump: &Value, paragraph: usize) -> Vec<f64> {
    dump["paint"]["text"][paragraph]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|op| op["op"] == "newline" && op["leading"] == 0)
        .map(|op| op["x_offset"].as_f64().unwrap())
        .collect()
}

/// The adjustments (in 1/1000 em) that the glyphs of the first line have in the `kerned` operator:
/// the trimmed half of a glyph is a move of 500 behind it.
fn trims(dump: &Value, paragraph: usize) -> usize {
    dump["paint"]["text"][paragraph]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|op| op["op"] == "kerned")
        .flat_map(|op| op["items"].as_array().unwrap())
        .filter(|item| item.as_f64() == Some(500.0))
        .count()
}

const BRACKETS: &str = "あ「あ」。い";

#[test]
fn adjacent_punctuation_collapses_with_normal() {
    // `」` in front of `。` is trimmed: `。` is closing punctuation, and `」` has nothing else to
    // trim in front of the `い`, nor does `。`
    let normal = dump("pairs", "", &format!("<p>{BRACKETS}</p>"));
    assert_eq!(trims(&normal, 0), 1);
    assert_eq!(lines(&normal, 0), [BRACKETS]);
}

#[test]
fn space_all_trims_nothing() {
    let dump = dump("space_all", "text-spacing-trim: space-all", &format!("<p>{BRACKETS}</p>"));
    assert_eq!(trims(&dump, 0), 0);
}

#[test]
fn trim_all_trims_every_bracket_and_stop() {
    let dump = dump("trim_all", "text-spacing-trim: trim-all", &format!("<p>{BRACKETS}</p>"));
    assert_eq!(trims(&dump, 0), 3);
}

#[test]
fn it_is_inherited() {
    let dump = dump("inherited", "", &format!("<div style=\"text-spacing-trim: trim-all\"><p>{BRACKETS}</p></div>"));
    assert_eq!(trims(&dump, 0), 3);
}

#[test]
fn an_invalid_value_is_ignored() {
    let dump = dump("invalid", "text-spacing-trim: trim-everything", &format!("<p>{BRACKETS}</p>"));
    assert_eq!(trims(&dump, 0), 1);
}

#[test]
fn a_closing_bracket_at_the_end_of_a_line_is_trimmed_if_the_line_does_not_fit_otherwise() {
    // ten letters and the stop are 110px: the stop cannot start a line, and with its blank half
    // trimmed the line is 105px, which is the width of the paragraph
    let body = "<p>ああああああああああ。ああ</p>";
    assert_eq!(lines(&dump("end_normal", "", body), 0), ["ああああああああああ。", "ああ"]);
    // spaced: the stop takes the last letter to the next line
    assert_eq!(lines(&dump("end_space_all", "text-spacing-trim: space-all", body), 0), ["あああああああああ", "あ。ああ"]);
}

#[test]
fn an_opening_bracket_at_the_start_of_a_line_is_trimmed_with_trim_start_and_trim_both() {
    let body = "<p>ああああああああああ「ああああ</p>";
    // the lines are 10 letters (the width is 105px), so the second one starts with the bracket
    for (name, css, expected) in [
        ("start_normal", "", vec![]),
        ("start_space_all", "text-spacing-trim: space-all", vec![]),
        ("start_trim_start", "text-spacing-trim: trim-start", vec![-5.0]),
        ("start_trim_both", "text-spacing-trim: trim-both", vec![-5.0]),
    ] {
        let dump = dump(name, css, body);
        assert_eq!(lines(&dump, 0)[1].chars().next(), Some('「'), "{name}: {:?}", lines(&dump, 0));
        assert_eq!(shifts(&dump, 0), expected, "{name}");
    }
}

#[test]
fn space_first_spaces_the_first_line_and_trims_the_others() {
    let body = "<p>「あああああああああ「あああ</p>";
    let dump = dump("first", "text-spacing-trim: space-first", body);
    assert_eq!(lines(&dump, 0), ["「あああああああああ", "「あああ"]);
    assert_eq!(shifts(&dump, 0), [-5.0]);
}

#[test]
fn what_is_trimmed_in_the_text_is_not_trimmed_again_at_the_start_of_a_line() {
    // the bracket after the closing one is trimmed in the text (`」「`), so the line that it
    // starts is not moved by another half
    let body = "<p>あああああああああ」「ああああ</p>";
    let dump = dump("twice", "text-spacing-trim: trim-start", body);
    assert_eq!(lines(&dump, 0)[1].chars().next(), Some('「'), "{:?}", lines(&dump, 0));
    assert_eq!(shifts(&dump, 0), Vec::<f64>::new());
}

#[test]
fn a_font_face_url_that_starts_with_a_slash_is_looked_up_in_the_resource_root() {
    // (web-platform-tests name their fonts like that: `/fonts/noto/cjk/...`)
    let dir = crate::common::tmp_dir(module_path!()).join("root_relative");
    std::fs::create_dir_all(dir.join("fonts")).unwrap();
    std::fs::create_dir_all(dir.join("tests")).unwrap();
    std::fs::copy(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/fonts/HaltTest.ttf"),
        dir.join("fonts/HaltTest.ttf"),
    )
    .unwrap();
    let input = dir.join("tests/input.html");
    std::fs::write(
        &input,
        "<style>@font-face { font-family: H; src: url('/fonts/HaltTest.ttf') } body { font: 10px H }</style><p>あ」。い</p>",
    )
    .unwrap();
    let output = common::umbruch()
        .unwrap()
        .arg("--dump-layout")
        .arg("-")
        .arg("--resource-root")
        .arg(&dir)
        .arg(&input)
        .arg(dir.join("output.pdf"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let dump: Value = serde_json::from_slice(&output.stdout).unwrap();
    let fonts: Vec<&str> = dump["paint"]["text"][0]["ops"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|op| op["op"] == "font")
        .map(|op| op["name"].as_str().unwrap())
        .collect();
    assert_eq!(fonts, ["Halt Test"]);
}

fn dump_wpt_vertical(name: &str, css: &str, body: &str) -> Value {
    let dir = crate::common::tmp_dir(module_path!()).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join(format!("trim_v_{name}.html"));
    std::fs::write(
        &input,
        format!(
            "<!DOCTYPE html><html lang=\"ja\"><meta charset=\"utf-8\">\
             <style>@font-face {{ font-family: halt-font; src: url('/fonts/noto/cjk/NotoSansCJKjp-Regular-subset-halt.otf') }} \
             @page {{ size: 400px 300px; margin: 20px }} \
             body {{ margin: 0; font: 20px/24px halt-font }} \
             p {{ margin: 0; writing-mode: vertical-rl; {css} }}</style>{body}"
        ),
    )
    .unwrap();
    let wpt_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/wpt");
    let output = common::umbruch()
        .unwrap()
        .arg("--dump-layout")
        .arg("-")
        .arg("--resource-root")
        .arg(&wpt_root)
        .arg(&input)
        .arg(dir.join(format!("trim_v_{name}.pdf")))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn vertical_upright_stop_at_line_end_is_trimmed_with_vhal() {
    // five ideographs and `。` are 6em; trimming the upright stop's blank bottom half with `vhal`
    // lets the line fit in 5.5em
    let body = "<p>国国国国国。国国</p>";
    assert_eq!(
        lines(&dump_wpt_vertical("v_end_normal", "height: 5.5em", body), 0),
        ["国国国国国。", "国国"]
    );
    assert_eq!(
        lines(&dump_wpt_vertical("v_end_space_all", "height: 5.5em; text-spacing-trim: space-all", body), 0),
        ["国国国国", "国。国国"]
    );
}

#[test]
fn vertical_opening_bracket_at_line_start_is_trimmed_in_mixed_and_upright() {
    let body = "<p>（国国</p>";
    for (name, extra) in [("v_start_mixed", ""), ("v_start_upright", "text-orientation: upright;")] {
        let normal = dump_wpt_vertical(&format!("{name}_normal"), extra, body);
        assert_eq!(shifts(&normal, 0), Vec::<f64>::new(), "{name}");
        let trimmed = dump_wpt_vertical(&format!("{name}_trim"), &format!("{extra} text-spacing-trim: trim-start"), body);
        assert_eq!(shifts(&trimmed, 0), [-10.0], "{name}");
    }
}
