//! Tests for `display: inline-block`, expressed against the layout dump.

use crate::common;

use serde_json::{Value, json};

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
        .arg(
            crate::common::pdf_dir()
                .join(format!("inline_block__{}.pdf", name)),
        )
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn f(value: &Value, key: &str) -> f64 {
    value[key].as_f64().unwrap()
}

/// The rects that are filled with `color`.
fn rects_with(dump: &Value, color: [u8; 3]) -> Vec<Value> {
    let color = json!([color[0], color[1], color[2], 255]);
    dump["paint"]["rects"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["color"] == color)
        .cloned()
        .collect()
}

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];

fn boxed(color: &str, style: &str, content: &str) -> String {
    format!(
        r#"<span style="display: inline-block; background-color: {}; {}">{}</span>"#,
        color, style, content
    )
}

#[test]
fn explicit_width_and_padding() {
    let dump = dump(
        "explicit",
        &format!(
            "<p>{}</p>",
            boxed(
                "#ff0000",
                "width: 100px; padding: 4px 6px; border: 2px solid #00ff00",
                "x"
            )
        ),
    );
    let background = &rects_with(&dump, RED)[0];
    // the dump reports the background over the border box: 100 + 2 * 6 + 2 * 2
    assert_eq!(f(background, "width"), 116.0);
    assert!(f(background, "height") >= 8.0);
    let borders = rects_with(&dump, GREEN);
    assert_eq!(borders.len(), 4);
    assert_eq!(f(&borders[0], "width"), 116.0);
}

#[test]
fn auto_width_shrinks_to_fit() {
    let dump = dump(
        "shrink",
        &format!("<p>{}</p>", boxed("#ff0000", "", "short")),
    );
    let background = &rects_with(&dump, RED)[0];
    assert!(
        f(background, "width") > 10.0 && f(background, "width") < 100.0,
        "{}",
        background
    );
}

#[test]
fn auto_width_is_limited_by_the_available_width_and_wraps() {
    let words = "word ".repeat(100);
    let dump = dump("wrap", &format!("<p>{}</p>", boxed("#ff0000", "", &words)));
    let background = &rects_with(&dump, RED)[0];
    // the page content is 604.7px wide
    assert!(f(background, "width") <= 604.8, "{}", background);
    assert!(f(background, "width") > 500.0, "{}", background);
    assert!(
        f(background, "height") > 40.0,
        "the text should wrap inside of the box"
    );
}

#[test]
fn boxes_share_a_line_and_wrap_when_they_do_not_fit() {
    let two_small = dump(
        "side_by_side",
        &format!(
            "<p>{} {}</p>",
            boxed("#ff0000", "width: 100px; height: 30px", ""),
            boxed("#0000ff", "width: 100px; height: 30px", "")
        ),
    );
    let (a, b) = (
        &rects_with(&two_small, RED)[0],
        &rects_with(&two_small, BLUE)[0],
    );
    assert_eq!(f(a, "y"), f(b, "y"));
    assert!(f(b, "x") >= f(a, "x") + 100.0);

    let two_wide = dump(
        "wrapped",
        &format!(
            "<p>{} {}</p>",
            boxed("#ff0000", "width: 400px; height: 30px", ""),
            boxed("#0000ff", "width: 400px; height: 30px", "")
        ),
    );
    let (a, b) = (
        &rects_with(&two_wide, RED)[0],
        &rects_with(&two_wide, BLUE)[0],
    );
    assert!(f(b, "y") >= f(a, "y") + 30.0);
    assert_eq!(f(a, "x"), f(b, "x"));
}

#[test]
fn box_without_text_sits_on_the_baseline() {
    // the bottom margin edge of an empty box is its baseline: the text and the box end together
    let dump = dump(
        "baseline_empty",
        &format!(
            r#"<style>p {{ margin: 0 }}</style><p>text {}</p>"#,
            boxed("#ff0000", "width: 20px; height: 40px", "")
        ),
    );
    let background = &rects_with(&dump, RED)[0];
    let baseline = f(&dump["paint"]["text"][0], "y");
    assert!((f(background, "y") + f(background, "height") - baseline).abs() < 0.01);
}

#[test]
fn baseline_of_a_box_is_the_baseline_of_its_last_line() {
    let dump = dump(
        "baseline_text",
        &format!(
            r#"<style>p {{ margin: 0 }}</style><p>before {} after</p>"#,
            boxed(
                "#ff0000",
                "width: 60px",
                "one two three four five six seven eight"
            )
        ),
    );
    let runs = dump["paint"]["text"].as_array().unwrap();
    // the surrounding text is one paragraph, the box has its own; their last baselines agree
    let mut baselines: Vec<f64> = runs.iter().map(|run| f(run, "y")).collect();
    let outer = baselines[0];
    baselines.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let box_last_line = {
        // the last line of the box: paragraphs advance by `newline` leading ops
        let inner = runs
            .iter()
            .find(|run| f(run, "y") != outer)
            .expect("the box paints its own text");
        let leadings: f64 = inner["ops"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|op| op["op"] == "newline")
            .map(|op| op["leading"].as_f64().unwrap())
            .sum();
        f(inner, "y") + leadings
    };
    assert!(
        (box_last_line - outer).abs() < 0.01,
        "outer {} box {}",
        outer,
        box_last_line
    );
}

#[test]
fn nested_boxes_are_placed_inside_each_other() {
    let inner = boxed("#0000ff", "width: 50px; height: 20px", "");
    let dump = dump(
        "nested",
        &format!(
            "<p>{}</p>",
            boxed(
                "#ff0000",
                "width: 200px; padding: 10px",
                &format!("a {} b", inner)
            )
        ),
    );
    let outer = &rects_with(&dump, RED)[0];
    let inner = &rects_with(&dump, BLUE)[0];
    assert!(f(inner, "x") >= f(outer, "x") + 10.0);
    assert!(f(inner, "x") + 50.0 <= f(outer, "x") + f(outer, "width"));
    assert!(f(inner, "y") >= f(outer, "y"));
    assert!(f(inner, "y") + 20.0 <= f(outer, "y") + f(outer, "height"));
}

#[test]
fn box_after_a_page_break_is_on_that_page() {
    let lines = "<div style=\"height: 20px\"></div>".repeat(50);
    let dump = dump(
        "second_page",
        &format!(
            "{}<p>{}</p>",
            lines,
            boxed("#ff0000", "width: 50px; height: 20px", "")
        ),
    );
    let background = &rects_with(&dump, RED)[0];
    assert_eq!(background["page"], 1);
    assert!(f(background, "y") < 200.0, "{}", background);
}

#[test]
fn text_in_a_box_is_painted_inside_of_the_box() {
    let dump = dump(
        "text_inside",
        &format!(
            "<p>x {}</p>",
            boxed("#ff0000", "width: 100px; padding: 5px", "hello")
        ),
    );
    let background = &rects_with(&dump, RED)[0];
    let runs = dump["paint"]["text"].as_array().unwrap();
    let inner = runs
        .iter()
        .find(|run| f(run, "x") > f(background, "x"))
        .expect("text in the box");
    assert!(f(inner, "x") >= f(background, "x") + 5.0 - 0.01);
    assert!(
        f(inner, "y") > f(background, "y")
            && f(inner, "y") < f(background, "y") + f(background, "height")
    );
}

#[test]
fn shrink_to_fit_counts_nested_boxes() {
    let inner = boxed("#0000ff", "width: 80px; height: 20px", "");
    let dump = dump(
        "nested_shrink",
        &format!("<p>{}</p>", boxed("#ff0000", "", &inner)),
    );
    let outer = &rects_with(&dump, RED)[0];
    let inner = &rects_with(&dump, BLUE)[0];
    assert_eq!(f(inner, "width"), 80.0);
    assert_eq!(f(outer, "width"), 80.0);
}

#[test]
fn absolute_position_makes_the_box_a_block() {
    let dump = dump(
        "absolute",
        r#"<div style="position: absolute; top: 0; left: 0"></div>
           <span style="display: inline-block; position: absolute; top: 100px; left: 50px; width: 30px; height: 30px; background-color: #ff0000"></span>"#,
    );
    let background = &rects_with(&dump, RED)[0];
    // the initial containing block starts at the page margin
    assert!((f(background, "x") - (94.5 + 50.0)).abs() < 0.01);
    assert_eq!(f(background, "width"), 30.0);
}

/// There is a break opportunity in front of and behind a box without any white space next to it.
#[test]
fn adjacent_boxes_without_white_space_wrap() {
    let boxes: String = (0..5)
        .map(|_| boxed("#ff0000", "width: 100px; height: 20px", ""))
        .collect();
    let dump = dump(
        "adjacent",
        &format!(
            r#"<style>body {{ margin: 0 }}</style><div style="width: 250px">{}</div>"#,
            boxes
        ),
    );
    let mut rows: Vec<(f64, f64)> = rects_with(&dump, RED)
        .iter()
        .map(|r| (f(r, "y"), f(r, "x")))
        .collect();
    rows.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(rows.len(), 5);
    // two boxes of 100px fit into 250px: lines of 2, 2 and 1 boxes
    let lines: Vec<f64> = rows.iter().map(|r| r.0).collect();
    assert_eq!(lines[0], lines[1]);
    assert!(lines[2] > lines[1] && lines[2] == lines[3]);
    assert!(lines[4] > lines[3]);
    // no gap between the boxes of a line
    assert_eq!(rows[1].1 - rows[0].1, 100.0);
    assert_eq!(rows[0].1, rows[2].1);
}

/// A box that is directly followed by text can end a line; the text continues on the next one.
#[test]
fn text_directly_behind_a_box_can_wrap_to_the_next_line() {
    let dump = dump(
        "box_then_text",
        &format!(
            r#"<style>body {{ margin: 0 }}</style><div style="width: 120px">{}tail</div>"#,
            boxed("#ff0000", "width: 100px; height: 20px", "")
        ),
    );
    // the text starts to the right of the box and moves back to the left edge with a line feed
    let ops = dump["paint"]["text"][0]["ops"].as_array().unwrap();
    let wrapped = ops.iter().any(|op| {
        op["op"] == "newline"
            && op["leading"].as_f64().unwrap_or(0.0) > 0.0
            && op["x_offset"].as_f64().unwrap_or(0.0) < 0.0
    });
    assert!(wrapped, "{}", dump["paint"]);
}

/// A box directly after another box is not placed twice or dropped when the line breaks
/// between them and white space follows.
#[test]
fn boxes_separated_by_white_space_are_not_duplicated() {
    let dump = dump(
        "separated",
        &format!(
            r#"<style>body {{ margin: 0 }}</style><div style="width: 150px">{} {} {}</div>"#,
            boxed("#ff0000", "width: 100px; height: 20px", ""),
            boxed("#ff0000", "width: 100px; height: 20px", ""),
            boxed("#ff0000", "width: 100px; height: 20px", "")
        ),
    );
    let boxes = rects_with(&dump, RED);
    assert_eq!(boxes.len(), 3);
    let mut ys: Vec<f64> = boxes.iter().map(|b| f(b, "y")).collect();
    ys.dedup();
    assert_eq!(ys.len(), 3, "each box is on its own line");
}

/// The `y` of the paint rect of `color` (the first one).
fn y_of(dump: &Value, color: [u8; 3]) -> f64 {
    f(&rects_with(dump, color)[0], "y")
}

#[test]
fn white_space_after_a_box_that_fills_the_line_does_not_make_a_line() {
    // The box is as wide as the container or wider; the space behind it, in front of the block,
    // hangs: the green block follows the line of the box at the same distance as with a narrower
    // box, and not a line lower.
    let page = |width: u32| {
        dump(
            &format!("full_line_{}", width),
            &format!(
                "<style>body{{margin:0}}</style><div style='width:288px'>\
                 <span style='display:inline-block;width:{}px;height:50px;background:#f00'></span>\n\
                 <div style='height:10px;background:#0f0'></div></div>",
                width
            ),
        )
    };
    let narrow = y_of(&page(250), GREEN) - y_of(&page(250), RED);
    for width in [288, 300] {
        let dump = page(width);
        assert_eq!(y_of(&dump, GREEN) - y_of(&dump, RED), narrow, "width {}", width);
    }
}

#[test]
fn a_box_without_width_is_on_its_line() {
    // 100px wide with a margin of -100px: its margin box has no width at all
    let dump = dump(
        "zero_width",
        "<style>body{margin:0}</style>\
         <span style='display:inline-block;width:100px;height:100px;margin-left:-100px;background:#0f0'></span> ",
    );
    let green = &rects_with(&dump, GREEN)[0];
    assert_eq!(f(green, "width"), 100.0);
    // (without a line the box stayed at the origin of the page, at its negative margin)
    assert!(f(green, "y") > 1.0 && f(green, "x") > -99.0, "{green}");
}

#[test]
fn a_no_break_character_glues_an_inline_block_to_the_text() {
    let lines = |name: &str, text: &str| -> usize {
        let dir = crate::common::tmp_dir(module_path!());
        let input = dir.join(format!("glue_{name}.html"));
        std::fs::write(
            &input,
            format!("<style>div {{ width: 30px; font-size: 20px }} i {{ display: inline-block; width: 20px }}</style><div>{text}</div>"),
        )
        .unwrap();
        let output = crate::common::umbruch()
            .unwrap()
            .args(["--dump-layout", "-"])
            .arg(&input)
            .arg(dir.join(format!("glue_{name}.pdf")))
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let dump: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        // (the box has no line)
        dump["fragment_tree"]["fragments"].as_array().unwrap().iter().filter(|fragment| fragment["kind"] == "line").count()
    };
    assert_eq!(lines("text", "MM<i></i>MM"), 3);
    // a word joiner and a narrow no-break space, also if they are in an element of their own
    assert_eq!(lines("behind", "<i></i>&#x2060;MM"), 1);
    assert_eq!(lines("before", "MM&#x202f;<i></i>"), 1);
    assert_eq!(lines("span", "MM<span>&#x2060;</span><i></i>"), 1);
    // but a line breaks next to U+00A0 (CSS Text 3, 5.1)
    assert_eq!(lines("nbsp", "MM&nbsp;<i></i>"), 2);
}
