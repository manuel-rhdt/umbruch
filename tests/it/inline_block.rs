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

/// Lays out every one of the `boxes` on a line of its own, behind a blue mark that stands on the baseline of the line. Returns
/// how far the bottom of the first box of the color `mark` that is in it is above the baseline.
///
/// `RED` in a box is a red mark that stands on the baseline of its text.
fn above_the_baseline(name: &str, mark: [u8; 3], boxes: &[&str]) -> Vec<f64> {
    let lines: String = boxes
        .iter()
        .map(|content| format!("<div class=line><i style='background: #00f'></i>{}</div>", content.replace("RED", "<i style='background: #f00'></i>")))
        .collect();
    let dump = dump(
        name,
        &format!(
            "<style>@page {{ size: 300px 4000px; margin: 0 }} body, pre, button {{ margin: 0; font: 10px/20px sans-serif }}
             i {{ display: inline-block; width: 2px; height: 2px }} span {{ display: inline-block }}
             .line {{ border-bottom: 1px solid #000 }}</style>{lines}",
        ),
    );
    let bottoms = |color| -> Vec<f64> { rects_with(&dump, color).iter().map(|mark| f(mark, "y") + f(mark, "height")).collect() };
    let (baselines, marks) = (bottoms(BLUE), bottoms(mark));
    assert_eq!((baselines.len(), marks.len()), (boxes.len(), boxes.len()), "every line has one mark of each kind");
    baselines.iter().zip(marks).map(|(baseline, mark)| baseline - mark).collect()
}

fn assert_all(name: &str, mark: [u8; 3], above: f64, boxes: &[&str]) {
    for (found, content) in above_the_baseline(name, mark, boxes).iter().zip(boxes) {
        assert!((found - above).abs() < 0.01, "the mark is {found} above the baseline, not {above}: {content}");
    }
}

#[test]
fn a_box_with_blocks_is_aligned_with_the_last_line_in_it() {
    assert_all(
        "last_line",
        RED,
        0.0,
        &[
            "<span><div>a</div><div>bRED</div></span>",
            "<span>a<div>b</div>cRED</span>",
            "<span><div>a</div><div><div>b</div><div style='padding: 3px; border: 2px solid; margin: 5px 0'>c<br>dRED</div></div></span>",
            "<span style='margin: 7px 0 -3px; padding: 3px 0 5px'><div>a</div><ul style='margin: 6px 0'><li>b<li>cRED</ul></span>",
            "<span><pre>a\nb\ncRED</pre></span>",
            "<span dir=rtl><div>a</div><div>bRED</div></span>",
            // a box in the last line, and a box in a flex item
            "<span><div>a</div><div>b<span><div>c</div><div>dRED</div></span></div></span>",
            "<span style='display: inline-flex; align-items: baseline'><b>a</b><b><span><div>b</div><div>cRED</div></span></b></span>",
            // what is behind it has no line, or is out of the flow
            "<span><div>aRED</div><div style='height: 13px'></div></span>",
            "<span><div>aRED</div><div style='position: absolute'>b</div><div style='float: left'>c</div><div style='display: none'>d</div></span>",
            "<span><div>aRED</div><div style='writing-mode: vertical-rl'><div>b</div></div></span>",
            "<span><div>aRED</div><div style='writing-mode: vertical-rl; overflow: hidden'>b</div></span>",
            // the box is higher or lower than its content
            "<span style='height: 90px'><div>a</div><div>bRED</div></span>",
            "<span style='height: 15px'><div>a</div><div>bRED</div></span>",
            // `clip` does not make a scroll container
            "<span style='overflow: clip'><div>a</div><div style='overflow: clip'>bRED</div></span>",
        ],
    );
}

#[test]
fn a_box_is_aligned_with_the_line_where_it_was_before_it_was_moved() {
    // (the mark is moved with the line)
    let boxes = [
        "<span><div>a</div><div style='position: relative; top: 9px'>bRED</div></span>",
        "<span><div>a</div><div style='position: relative; bottom: -9px'>bRED</div></span>",
        "<span style='height: 90px'><div>a</div><div style='position: relative; top: 10%'>bRED</div></span>",
        "<span><div style='position: relative; top: 4px'><div>a</div><div style='position: relative; top: 5px'>bRED</div></div></span>",
    ];
    assert_all("moved_line", RED, -9.0, &boxes);
}

#[test]
fn a_box_that_hides_its_overflow_stands_on_its_bottom_margin_edge() {
    let mark = "background: #0f0; margin-bottom: 4px";
    let boxes: Vec<String> = ["overflow: hidden", "overflow: auto", "overflow-x: hidden", "overflow: scroll; height: 9px"]
        .iter()
        .flat_map(|overflow| {
            [
                format!("<span style='{overflow}; {mark}'>a<br>b</span>"),
                // one that is the last block in a box: with its margin, and not with what is around it
                format!("<span style='padding-bottom: 7px'><div>a</div><div style='{overflow}; {mark}'>b</div></span>"),
            ]
        })
        .collect();
    let boxes: Vec<&str> = boxes.iter().map(String::as_str).collect();
    assert_all("hidden_overflow", GREEN, 4.0, &boxes);
    // so does one whose lines are in another direction
    let vertical = "<span style='writing-mode: vertical-rl; padding-bottom: 5px; background: #0f0; margin-bottom: 4px'><div>a</div><div>b</div></span>";
    assert_all("vertical_blocks", GREEN, 4.0, &[vertical]);
}

#[test]
fn a_button_that_hides_its_overflow_is_aligned_with_its_text() {
    let boxes = [
        "<button>aRED</button>",
        "<button style='overflow: hidden'>aRED</button>",
        "<button style='overflow: hidden'><div>a</div><div>bRED</div></button>",
        "<span><div>a</div><button style='display: block; overflow: hidden'>bRED</button></span>",
    ];
    assert_all("button_overflow", RED, 0.0, &boxes);
}

#[test]
fn a_table_in_a_box_is_not_what_the_box_is_aligned_with() {
    let table = "<table style='border-spacing: 0'><tr><td>b</table>";
    assert_all(
        "table_behind_a_line",
        RED,
        0.0,
        &[&format!("<span><div>aRED</div>{table}</span>"), &format!("<span>{table}<div>aRED</div></span>")],
    );
    assert_all("only_a_table", GREEN, 0.0, &[&format!("<span style='background: #0f0'>{table}</span>")]);
    // the box of a table itself, and a flex or a grid container are aligned with their first lines
    assert_all(
        "first_line",
        RED,
        0.0,
        &[
            "<span style='display: inline-table'><b style='display: table-row'><b style='display: table-cell'>aRED<br>b</b></b></span>",
            "<span style='display: inline-flex; flex-direction: column'><b>aRED</b><b>b</b></span>",
            "<span style='display: inline-grid; overflow: hidden'><b>aRED</b><b>b</b></span>",
            "<span><div style='display: flex; flex-direction: column'><b>aRED</b><b>b</b></div></span>",
        ],
    );
}

#[test]
fn a_box_with_columns_is_aligned_with_the_lowest_line_of_them() {
    let columns = "columns: 2; column-gap: 0; width: 80px; orphans: 1; widows: 1";
    assert_all(
        "columns",
        RED,
        0.0,
        &[
            &format!("<span style='{columns}'>a<br>bRED<br>c</span>"),
            &format!("<span style='{columns}; padding: 3px 0 5px; border: 1px solid'><div>a</div><div>bRED</div><div>c</div></span>"),
            &format!("<span><div>a</div><div style='{columns}; margin: 4px 0 6px'>b<br>cRED<br>d</div></span>"),
            &format!("<span style='{columns}'><div>a</div><div>b</div><div style='column-span: all'>cRED</div></span>"),
            &format!("<span style='{columns}'><div>a</div><div style='column-span: all'>b</div><div>c</div><div>dRED</div><div>e</div></span>"),
        ],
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
