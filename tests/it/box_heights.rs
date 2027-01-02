//! Boxes with a height of their own that go on over the end of a page or a column, expressed against the layout dump. What is
//! expected is what the specifications say:
//!
//! - <https://drafts.csswg.org/css-break-4/#box-splitting>: a box that is cut fills the page, and what it fills counts for its height.
//! - <https://drafts.csswg.org/css-flexbox-1/#pagination>: the same for a flex container, whose lines get less room therefore.
//! - <https://drafts.csswg.org/css-break-4/#possible-breaks>: where a box can be cut, and what is monolithic.
//! - <https://drafts.csswg.org/css-break-4/#parallel-flows>: what sticks out of a box is beside what follows it.

use crate::common;
use serde_json::Value;

/// A page of 200 x 160 pixels with a margin of 10: the content area is 140 pixels high, from 10 to 150.
const PAGE: &str = "@page{size:200px 160px;margin:10px}@font-face{font-family:Ahem;src:url(Ahem.ttf)}\
                    body{margin:0;font:10px/10px Ahem}p{margin:0}\
                    .b{background:#00f}.g{background:#0f0}.r{background:#f00;height:10px}.y{background:#ff0}";

const BLUE: [u8; 3] = [0, 0, 255];
const GREEN: [u8; 3] = [0, 255, 0];
const RED: [u8; 3] = [255, 0, 0];
const YELLOW: [u8; 3] = [255, 255, 0];

struct Printed {
    dump: Value,
    warnings: String,
}

impl Printed {
    /// The boxes of a color, as the page (the first is 0), the top below the top of the content area, and the height.
    fn parts(&self, color: [u8; 3]) -> Vec<(u64, i64, i64)> {
        let color = serde_json::json!([color[0], color[1], color[2], 255]);
        let rects = self.dump["paint"]["rects"].as_array().unwrap().iter().filter(|rect| rect["color"] == color);
        let get = |rect: &Value, key: &str| rect[key].as_f64().unwrap().round() as i64;
        let mut parts: Vec<_> = rects.map(|rect| (rect["page"].as_u64().unwrap(), get(rect, "y") - 10, get(rect, "height"))).collect();
        parts.sort();
        parts
    }

    /// The same for the boxes that are placed in a box around them.
    fn positioned(&self) -> Vec<(u64, i64)> {
        let fragments = self.dump["fragment_tree"]["fragments"].as_array().unwrap().iter();
        let placed = fragments.filter(|fragment| fragment["kind"] == "box" && !fragment["containing_block"].is_null());
        placed.map(|fragment| (fragment["page"].as_u64().unwrap(), fragment["rect"][1].as_f64().unwrap().round() as i64 - 10)).collect()
    }
}

fn print(name: &str, body: &str) -> Printed {
    let dir = common::tmp_dir(module_path!()).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::create_dir_all(common::pdf_dir()).unwrap();
    std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/wpt/fonts/Ahem.ttf"), dir.join("Ahem.ttf")).unwrap();
    let input = dir.join(format!("box_heights__{name}.html"));
    std::fs::write(&input, format!("<!doctype html><style>{PAGE}</style>{body}")).unwrap();
    let pdf = common::pdf_dir().join(format!("box_heights__{name}.pdf"));
    // (a box that is painted and is not in the paint order is an error)
    let mut command = common::umbruch().unwrap();
    command.env("UMBRUCH_STRICT_PAINT", "1").args(["--no-system-fonts", "--dump-layout", "-"]).arg(&input).arg(pdf);
    let output = command.output().unwrap();
    let warnings = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "{name}: {warnings}");
    assert!(!warnings.contains("not printed"), "{name}: {warnings}");
    assert!(!warnings.contains("counted"), "{name}: {warnings}");
    Printed { dump: serde_json::from_slice(&output.stdout).unwrap(), warnings }
}

/// Boxes that are `heights` high.
fn boxes(class: &str, heights: &[u32]) -> String {
    heights.iter().map(|height| format!("<div class={class} style='height:{height}px'></div>")).collect()
}

fn green(heights: &[u32]) -> String {
    boxes("g", heights)
}

/// Green boxes that cannot be cut.
fn solid(heights: &[u32]) -> String {
    heights.iter().map(|height| format!("<svg style='display:block;flex:none;width:12px;height:{height}px;background:#0f0'></svg>")).collect()
}

const AFTER: &str = "<div class=r></div>";

#[test]
fn a_box_that_is_higher_than_a_page_goes_on() {
    let printed = print("empty", &format!("<div class=b style='height:300px'></div>{AFTER}"));
    assert_eq!(printed.parts(BLUE), [(0, 0, 140), (1, 0, 140), (2, 0, 20)]);
    assert_eq!(printed.parts(RED), [(2, 20, 10)]);
    // the boxes in it are split as they are in a box without a height, and what is left of a page counts for the height: 280 are
    // on the first two pages, though only 200 of the content are
    let printed = print("content", &format!("<div class=b style='height:300px'>{}</div>{AFTER}", green(&[50; 5])));
    assert_eq!(printed.parts(GREEN), [(0, 0, 50), (0, 50, 50), (1, 0, 50), (1, 50, 50), (2, 0, 50)]);
    assert_eq!(printed.parts(BLUE), [(0, 0, 140), (1, 0, 140), (2, 0, 20)]);
    // what follows the box is beside the content that sticks out of it
    assert_eq!(printed.parts(RED), [(2, 20, 10)]);
}

#[test]
fn the_content_of_a_box_with_a_height_is_on_the_page_that_has_room_for_it() {
    // (this was one box: it was on the next page, and its content below that was lost)
    let body = format!("{}<div class=b style='height:130px'>{}</div>{AFTER}", boxes("y", &[60]), green(&[40, 40, 40]));
    let printed = print("starts", &body);
    assert_eq!(printed.parts(GREEN), [(0, 60, 40), (0, 100, 40), (1, 0, 40)]);
    assert_eq!(printed.parts(BLUE), [(0, 60, 80), (1, 0, 50)]);
    assert_eq!(printed.parts(RED), [(1, 50, 10)]);
    // content that goes on below its box
    let printed = print("sticks_out", &format!("<div class=b style='height:20px'>{}</div>", green(&[100, 100])));
    assert_eq!(printed.parts(GREEN), [(0, 0, 100), (1, 0, 100)]);
    assert_eq!(printed.parts(BLUE), [(0, 0, 20)]);
    // a paragraph, with its orphans and widows
    let lines = "x<br>".repeat(16);
    let printed = print("lines", &format!("{}<div class=b style='height:200px;orphans:2;widows:4'>{lines}</div>", boxes("y", &[10])));
    assert_eq!(printed.parts(BLUE), [(0, 10, 130), (1, 0, 70)]);
}

#[test]
fn a_box_with_nothing_in_it_is_whole_on_a_page_and_not_in_a_column() {
    // there is nothing to break behind: it is on the next page, which has room for it
    let printed = print("whole", &format!("{}<div class=b style='height:90px'></div>", boxes("y", &[100])));
    assert_eq!(printed.parts(BLUE), [(1, 0, 90)]);
    // (the same for the items of a flex container)
    let items = "<div class=b style='flex:1'></div>".repeat(2);
    let printed = print("whole_items", &format!("{}<div style='display:flex;height:90px'>{items}</div>", boxes("y", &[100])));
    assert_eq!(printed.parts(BLUE), [(1, 0, 90), (1, 0, 90)]);
    // the columns are balanced, as the tests of the working group want them to be
    let printed = print("columns", "<div style='columns:2;column-gap:0'><div class=b style='height:100px'></div></div>");
    assert_eq!(printed.parts(BLUE), [(0, 0, 50), (0, 0, 50)]);
}

#[test]
fn a_small_box_is_kept_whole_on_a_page() {
    // (up to half of the page)
    let body = |height: u32| format!("{}<div class=b style='height:{height}px'>{}</div>", boxes("y", &[100]), green(&[30, 30]));
    assert_eq!(print("small", &body(60)).parts(GREEN), [(1, 0, 30), (1, 30, 30)]);
    let printed = print("not_small", &body(80));
    assert_eq!(printed.parts(GREEN), [(0, 100, 30), (1, 0, 30)]);
    assert_eq!(printed.parts(BLUE), [(0, 100, 40), (1, 0, 40)]);
}

#[test]
fn a_box_with_a_least_height_is_split() {
    let printed = print("min", &format!("<div class=b style='min-height:250px'>{}</div>{AFTER}", green(&[100])));
    assert_eq!(printed.parts(BLUE), [(0, 0, 140), (1, 0, 110)]);
    assert_eq!(printed.parts(RED), [(1, 110, 10)]);
    // the room that the second box leaves on the first page counts
    let printed = print("min_gap", &format!("<div class=b style='min-height:250px'>{}</div>{AFTER}", green(&[100, 100])));
    assert_eq!(printed.parts(BLUE), [(0, 0, 140), (1, 0, 110)]);
    // a box that is higher than that is as high as its content
    let printed = print("min_grows", &format!("<div class=b style='min-height:150px'>{}</div>{AFTER}", green(&[100, 100])));
    assert_eq!(printed.parts(BLUE), [(0, 0, 140), (1, 0, 100)]);
    assert_eq!(printed.parts(RED), [(1, 100, 10)]);
    // what follows one that ends a bit below the page is not lost
    let printed = print("min_page", &format!("<div class=b style='min-height:145px'><p>x</div>{AFTER}"));
    assert_eq!(printed.parts(RED), [(1, 5, 10)]);
}

#[test]
fn other_properties_that_give_a_height() {
    let printed = print("max", &format!("<div class=b style='max-height:200px'>{}</div>{AFTER}", green(&[70; 4])));
    assert_eq!(printed.parts(GREEN), [(0, 0, 70), (0, 70, 70), (1, 0, 70), (1, 70, 70)]);
    assert_eq!(printed.parts(BLUE), [(0, 0, 140), (1, 0, 60)]);
    assert_eq!(printed.parts(RED), [(1, 60, 10)]);
    let printed = print("ratio", &format!("<div class=b style='width:100px;aspect-ratio:1/2'><p>x</div>{AFTER}"));
    assert_eq!(printed.parts(BLUE), [(0, 0, 140), (1, 0, 60)]);
    assert_eq!(printed.parts(RED), [(1, 60, 10)]);
    // a percentage in a box that is split is of the height of it as a whole
    let printed = print("percentage", "<div class=b style='height:200px'><div class=g style='height:25%'></div></div>");
    assert_eq!(printed.parts(GREEN), [(0, 0, 50)]);
}

#[test]
fn the_border_of_a_box_is_where_it_starts_and_ends() {
    let printed = print("border", "<div class=y style='height:290px;border:solid #00f;border-width:5px 0'></div>");
    assert_eq!(printed.parts(YELLOW), [(0, 0, 140), (1, 0, 140), (2, 0, 20)]);
    assert_eq!(printed.parts(BLUE), [(0, 0, 5), (2, 15, 5)]);
}

#[test]
fn monolithic_boxes_are_whole_if_a_page_has_room_for_them() {
    for (name, style) in [("hidden", "overflow:hidden"), ("scroll", "overflow:auto"), ("size", "contain:size"), ("strict", "contain:strict")] {
        let body = |height: u32| format!("{}<div class=b style='{style};height:{height}px'>{}</div>", boxes("y", &[80]), green(&[30, 30, 30]));
        let printed = print(name, &body(90));
        assert_eq!(printed.parts(GREEN), [(1, 0, 30), (1, 30, 30), (1, 60, 30)], "{name}");
        assert_eq!(printed.parts(BLUE), [(1, 0, 90)], "{name}");
        assert!(!printed.warnings.contains("not supported"), "{name}: {}", printed.warnings);
    }
    // nothing of one that is higher than a page is lost
    let printed = print("hidden_high", &format!("<div class=b style='overflow:hidden;height:300px'>{}</div>", green(&[100, 100])));
    assert_eq!(printed.parts(GREEN), [(0, 0, 100), (1, 0, 100)]);
    assert_eq!(printed.parts(BLUE), [(0, 0, 140), (1, 0, 140), (2, 0, 20)]);
    // one without a height is not monolithic
    let printed = print("hidden_auto", &format!("{}<div class=b style='overflow:hidden'>{}</div>", boxes("y", &[80]), green(&[40, 40])));
    assert_eq!(printed.parts(GREEN), [(0, 80, 40), (1, 0, 40)]);
    // form controls
    let printed = print("control", &format!("{}<textarea class=b style='display:block;height:90px;border:0;padding:0'></textarea>", boxes("y", &[80])));
    assert_eq!(printed.parts(BLUE), [(1, 0, 90)]);
}

#[test]
fn a_flex_container_keeps_its_height() {
    let container = |style: &str, items: &str| format!("<div class=b style='display:flex;height:300px;{style}'>{items}</div>{AFTER}");
    let parts = [(0, 0, 140), (1, 0, 140), (2, 0, 20)];
    // the space between the items is left out where a page ends, like a gap
    let printed = print("between", &container("flex-direction:column;justify-content:space-between", &green(&[50, 50])));
    assert_eq!(printed.parts(GREEN), [(0, 0, 50), (1, 0, 50)]);
    assert_eq!(printed.parts(BLUE), parts);
    assert_eq!(printed.parts(RED), [(2, 20, 10)]);
    // (from 100 to 200)
    let printed = print("center", &container("flex-direction:column;justify-content:center", &green(&[50, 50])));
    assert_eq!(printed.parts(GREEN), [(1, 0, 50), (1, 50, 50)]);
    assert_eq!(printed.parts(BLUE), parts);
    // the last item is at the bottom, from 250 to 300, where a page ends: it is on the next one
    let printed = print("end", &container("flex-direction:column;justify-content:flex-end", &green(&[50, 50])));
    assert_eq!(printed.parts(GREEN), [(1, 60, 50), (2, 0, 50)]);
    // an item that is stretched is as high as the container on every page
    let printed = print("stretched", &container("", "<div class=y style='width:50px'><p>x</div>"));
    assert_eq!(printed.parts(YELLOW), parts);
    let printed = print("grows", &container("flex-direction:column", "<div class=y style='flex:1'><p>x</div>"));
    assert_eq!(printed.parts(YELLOW), parts);
    let grid = format!("<div class=b style='display:grid;height:300px'><div class=y><p>x</div></div>{AFTER}");
    let printed = print("grid", &grid);
    assert_eq!(printed.parts(YELLOW), parts);
    assert_eq!(printed.parts(RED), [(2, 20, 10)]);
}

#[test]
fn an_item_with_nothing_in_it_is_split_if_its_container_gives_it_a_height() {
    // (between a header and a footer)
    let kids = |spacer: &str| format!("<div class=g style='height:50px'></div><div class=y style='{spacer}'></div><div class=g style='height:50px'></div>");
    let column = |height: u32| format!("<div style='display:flex;flex-direction:column;height:{height}px'>{}</div>{AFTER}", kids("flex:1"));
    let rows = format!("<div style='display:grid;grid-template-rows:auto 1fr auto;height:300px'>{}</div>{AFTER}", kids(""));
    for (name, body) in [("spacer_column", column(300)), ("spacer_rows", rows)] {
        let printed = print(name, &body);
        assert_eq!(printed.parts(YELLOW), [(0, 50, 90), (1, 0, 110)], "{name}");
        // The footer has no room below that. The room that it leaves counts for the height of the container, which ends 20 down
        // the third page, and what follows it is there.
        assert_eq!(printed.parts(GREEN), [(0, 0, 50), (2, 0, 50)], "{name}");
        assert_eq!(printed.parts(RED), [(2, 20, 10)], "{name}");
    }
    let printed = print("spacer_ends", &column(220));
    assert_eq!(printed.parts(YELLOW), [(0, 50, 90), (1, 0, 30)]);
    assert_eq!(printed.parts(GREEN), [(0, 0, 50), (1, 30, 50)]);
    assert_eq!(printed.parts(RED), [(1, 80, 10)]);
    // (every part is painted once)
    let printed = print("beside", &format!("<div style='display:flex;height:300px'><div class=y style='flex:1'></div></div>{AFTER}"));
    assert_eq!(printed.parts(YELLOW), [(0, 0, 140), (1, 0, 140), (2, 0, 20)]);
}

#[test]
fn a_box_around_everything_ends_where_its_height_does() {
    // it is in the flow of the pages, and so is its content
    let content = green(&[100, 100]);
    for (name, body) in [
        ("only_height", format!("<div class=b style='height:20px'>{content}</div>")),
        ("only_around", format!("<div class=b><div style='height:20px'>{content}</div></div>")),
        ("only_max", format!("<div class=b style='max-height:20px'>{content}</div>")),
        ("only_percentage", format!("<style>html,body{{height:80px}}</style><div class=b style='height:25%'>{content}</div>")),
    ] {
        let printed = print(name, &body);
        assert_eq!(printed.parts(GREEN), [(0, 0, 100), (1, 0, 100)], "{name}");
        assert_eq!(printed.parts(BLUE), [(0, 0, 20)], "{name}");
    }
    // (with its border, and with a positioned box at its bottom)
    let positioned = "<div style='position:absolute;bottom:0;width:9px;height:9px'></div>";
    let body = format!("<div style='position:relative;box-sizing:border-box;height:100px;border:solid #00f;border-width:5px 0'>{positioned}{content}</div>");
    let printed = print("only_border", &body);
    assert_eq!(printed.parts(BLUE), [(0, 0, 5), (0, 95, 5)]);
    assert_eq!(printed.positioned(), [(0, 86)]);
    // one that has only a least height is as high as what is in it
    let printed = print("only_min", &format!("<div class=b style='min-height:20px'>{content}</div>"));
    assert_eq!(printed.parts(BLUE), [(0, 0, 140), (1, 0, 100)]);
}

#[test]
fn a_body_that_is_higher_than_a_page_goes_on() {
    // (the second box was on the second page, though the first one has room for it, and nothing was below it)
    for style in ["height:300px", "min-height:300px", "height:300px;display:flex;flex-direction:column"] {
        let printed = print("high_body", &format!("<style>body{{background:none;{style}}}</style><body class=b>{}", solid(&[70, 30])));
        assert_eq!(printed.parts(GREEN), [(0, 0, 70), (0, 70, 30)], "{style}");
    }
    let body = |class: &str, height: &str| format!("<style>html{{background:#fff}}body{{{height}}}{class}</style><body class=b>{}", solid(&[70, 30]));
    for height in ["height:300px", "min-height:300px"] {
        let printed = print("high_body", &body("", height));
        assert_eq!(printed.parts(BLUE), [(0, 0, 140), (1, 0, 140), (2, 0, 20)], "{height}");
    }
}

#[test]
fn the_items_of_a_body_with_a_height_are_as_high_as_in_all_of_it() {
    // the first item is less high than it says, as there is no room in the body
    for item in ["height:100px", "flex:0 1 100px", "flex:1;height:50px"] {
        let style = "body{display:flex;flex-direction:column;height:100vh}";
        let printed = print("flexible", &format!("<style>{style}</style><div class=b style='{item}'>{}</div>{}", solid(&[20]), solid(&[70, 90])));
        assert_eq!(printed.parts(BLUE), [(0, 0, 20)], "{item}");
        assert_eq!(printed.parts(GREEN), [(0, 0, 20), (0, 20, 70), (1, 0, 90)], "{item}");
    }
}

#[test]
fn what_only_the_pages_have_works_in_a_box_with_a_height() {
    // the note is at the bottom of the page that has the call
    let call = "<p>x<span style='float:footnote'><b style='display:block;height:20px;background:#ff0'></b></span></p>";
    for style in ["height:250px", "min-height:250px", "max-height:120px"] {
        let name = format!("footnote_{}", style.split(':').next().unwrap());
        let printed = print(&name, &format!("{}<div style='{style}'>{}{call}</div>{}", green(&[100]), green(&[80]), green(&[100])));
        assert_eq!(printed.parts(YELLOW), [(1, 120, 20)], "{style}");
    }
    // a page is left out in front of a box that starts on a right one, and it counts for no height
    for style in ["height:250px", "min-height:250px", "height:250px;display:flex;flex-direction:column"] {
        let name = format!("right_{}", style.split([':', ';']).step_by(2).collect::<String>());
        let kid = "<div class=y style='height:20px;break-before:right'></div>";
        let printed = print(&name, &format!("{AFTER}<div class=b style='{style}'>{}{kid}</div>{AFTER}", green(&[20])));
        assert_eq!(printed.parts(YELLOW), [(2, 0, 20)], "{style}");
        assert_eq!(printed.parts(BLUE), [(0, 10, 130), (2, 0, 120)], "{style}");
        assert_eq!(printed.parts(RED), [(0, 0, 10), (2, 120, 10)], "{style}");
    }
    // a box with a least height that has boxes on pages of another size
    let body = "<style>@page big{size:200px 220px}</style>\
                <div style='min-height:150px'><p>x</p><div style='page:big'><div class=y style='height:180px;contain:size'></div></div></div>";
    // (it is higher than the other pages: `print` checks that all of it is printed)
    let printed = print("named", &format!("{body}{AFTER}"));
    assert_eq!(printed.parts(YELLOW), [(1, 0, 180)]);
}

#[test]
fn what_follows_an_item_that_is_higher_than_a_page_is_not_lost() {
    for (name, style) in [("column", "display:flex;flex-direction:column"), ("rows", "display:grid"), ("block", "")] {
        let printed = print(&format!("high_item_{name}"), &format!("<div style='{style}'><div class=b style='height:400px;flex:none'></div>{AFTER}</div>"));
        assert_eq!(printed.parts(BLUE), [(0, 0, 140), (1, 0, 140), (2, 0, 120)], "{name}");
        assert_eq!(printed.parts(RED), [(2, 120, 10)], "{name}");
    }
}

#[test]
fn a_box_with_a_height_in_a_float_or_a_cell_is_split() {
    let inside = format!("<div class=b style='height:200px'>{}</div>", green(&[60, 60, 60]));
    for (name, body) in [
        ("float", format!("<div style='float:left;width:50px'>{inside}</div>")),
        ("float_itself", format!("<div class=b style='float:left;width:50px;height:200px'>{}</div>", green(&[60, 60, 60]))),
        ("cell", format!("<table style='border-spacing:0'><td style='padding:0;width:50px'>{inside}</table>")),
        ("item", format!("<div style='display:flex'><div style='width:50px'>{inside}</div></div>")),
        // (what no page has room for is split, whatever it is)
        ("float_monolithic", format!("<div style='float:left;width:50px'><div class=b style='height:200px;contain:size'>{}</div></div>", green(&[60, 60, 60]))),
    ] {
        let printed = print(&format!("in_{name}"), &body);
        assert_eq!(printed.parts(GREEN), [(0, 0, 60), (0, 60, 60), (1, 0, 60)], "{name}");
        assert_eq!(printed.parts(BLUE), [(0, 0, 140), (1, 0, 60)], "{name}");
    }
}

#[test]
fn what_follows_a_container_is_beside_what_sticks_out_of_it() {
    for (name, style) in [("block", ""), ("row", "display:flex"), ("column", "display:flex;flex-direction:column"), ("grid", "display:grid")] {
        // (the content ends 90 down the second page, and the box 40)
        let body = format!("<div class=b style='{style};height:180px'><div style='flex:none;width:50px'>{}</div></div>{AFTER}", green(&[50, 50, 50, 40]));
        let printed = print(&format!("beside_{name}"), &body);
        assert_eq!(printed.parts(GREEN), [(0, 0, 50), (0, 50, 50), (1, 0, 50), (1, 50, 40)], "{name}");
        assert_eq!(printed.parts(BLUE), [(0, 0, 140), (1, 0, 40)], "{name}");
        assert_eq!(printed.parts(RED), [(1, 40, 10)], "{name}");
    }
}

#[test]
fn a_table_that_a_container_stretches_is_as_high_as_the_container() {
    let table = "<table class=b style='border-spacing:0'><td style='padding:0'><p>x</table>";
    let printed = print("table_stretched", &format!("{}<div style='display:flex;height:100px'>{table}</div>", boxes("y", &[80])));
    assert_eq!(printed.parts(BLUE), [(1, 0, 100)]);
}

#[test]
fn a_forced_break_in_a_box_with_a_height() {
    let body = "<div class=b style='height:100px'><div class=g style='height:20px'></div><div class=g style='height:20px;break-before:page'></div></div>";
    let printed = print("forced", body);
    assert_eq!(printed.parts(GREEN), [(0, 0, 20), (1, 0, 20)]);
    assert_eq!(printed.parts(BLUE), [(0, 0, 100)]);
    // the rest of the first page counts for the height
    let body = "<div class=b style='height:200px'><div class=g style='height:20px'></div><div class=g style='height:20px;break-before:page'></div></div>";
    let printed = print("forced_high", body);
    assert_eq!(printed.parts(BLUE), [(0, 0, 140), (1, 0, 60)]);
}

#[test]
fn columns_in_a_box_with_a_height() {
    // the columns are as high as the least height that the container can have
    let columns = |style: &str| format!("<div class=b style='columns:2;column-gap:0;column-fill:auto;{style}'>{}</div>{AFTER}", green(&[25; 4]));
    for (name, style) in [("height", "height:50px"), ("max_height", "max-height:50px")] {
        let printed = print(&format!("columns_{name}"), &columns(style));
        assert_eq!(printed.parts(GREEN), [(0, 0, 25), (0, 0, 25), (0, 25, 25), (0, 25, 25)], "{name}");
        assert_eq!(printed.parts(RED), [(0, 50, 10)], "{name}");
    }
    // a box in the columns is cut where they end, balanced or not (the rest of what does not fit is below the last column)
    for (name, style) in [("height", "height:60px"), ("max_height", "max-height:60px"), ("fill", "max-height:60px;column-fill:auto")] {
        let body = format!("<div class=b style='columns:2;column-gap:0;{style}'>{}</div>{AFTER}", green(&[40; 4]));
        let printed = print(&format!("columns_cut_{name}"), &body);
        assert_eq!(printed.parts(GREEN), [(0, 0, 20), (0, 0, 40), (0, 20, 40), (0, 40, 20), (0, 60, 40)], "{name}");
        assert_eq!(printed.parts(BLUE), [(0, 0, 60)], "{name}");
        assert_eq!(printed.parts(RED), [(0, 60, 10)], "{name}");
    }
    // a container that goes on over the page: the columns of the first page are full
    let body = format!("<div class=b style='columns:2;column-gap:0;column-fill:auto;height:200px'>{}</div>{AFTER}", green(&[70; 6]));
    let printed = print("columns_pages", &body);
    let first = [(0, 0, 70), (0, 0, 70), (0, 70, 70), (0, 70, 70)];
    assert_eq!(printed.parts(GREEN)[..4], first);
    assert_eq!(printed.parts(GREEN).len(), 6);
    assert_eq!(printed.parts(BLUE), [(0, 0, 140), (1, 0, 60)]);
}

#[test]
fn positioned_boxes_are_in_one_part_of_a_box_that_is_split() {
    let around = |inset: &str| format!("<div class=b style='position:relative;height:300px'><div style='position:absolute;height:20px;width:20px;{inset}'></div></div>");
    for (name, inset, place) in [("top", "top:0", (0, 0)), ("second", "top:150px", (1, 10)), ("bottom", "bottom:0", (2, 0))] {
        assert_eq!(print(&format!("inset_{name}"), &around(inset)).positioned(), [place], "{name}");
    }
    // (the room that is left on a page is in a box with a least height: it is 240 high, and not 200)
    let float = "<div style='position:absolute;bottom:0;height:20px;width:20px'></div>";
    let printed = print("inset_least", &format!("<div style='position:relative;min-height:145px'>{float}{}</div>{AFTER}", green(&[100, 100])));
    assert_eq!(printed.positioned(), [(1, 80)]);
    // One without insets is where it would be in the flow. Its containing block is the page, and not the box that is split.
    let float = "<div style='position:absolute'>x</div>";
    let content = green(&[60; 5]);
    let cell = |content: &str| format!("<table style='border-spacing:0'><td style='padding:0;width:50px'>{content}</table>");
    let rows = "<tr><td style='padding:0'><div style='height:60px;width:50px'></div></td></tr>";
    let split: [(&str, Box<dyn Fn(&str) -> String>); 4] = [
        ("height", Box::new(|content| format!("<div style='height:400px'>{content}</div>"))),
        ("item", Box::new(|content| format!("<div style='display:flex'><div style='width:50px'>{content}</div></div>"))),
        ("cell", Box::new(cell)),
        ("nested", Box::new(move |content| format!("<div style='height:400px'>{}</div>", cell(content)))),
    ];
    for (name, around) in split {
        // (two of the boxes are on each of the first two pages)
        assert_eq!(print(&format!("static_first_{name}"), &around(&format!("{float}{content}"))).positioned(), [(0, 0)], "{name}");
        assert_eq!(print(&format!("static_last_{name}"), &around(&format!("{content}{float}"))).positioned(), [(2, 60)], "{name}");
    }
    // (in the fourth row, which is the second one on the second page)
    let table = format!("<table style='border-spacing:0'>{}<tr><td style='padding:0'>{float}y</td></tr></table>", rows.repeat(3));
    assert_eq!(print("static_row", &table).positioned(), [(1, 60)]);
    // behind a container that is split
    let printed = print("static_behind", &format!("<div style='display:flex'><div style='width:50px'>{content}</div></div>{float}"));
    assert_eq!(printed.positioned(), [(2, 60)]);
}

#[test]
fn a_fixed_box_in_a_box_that_is_split_is_on_every_page() {
    let printed = print("fixed", &format!("<div style='min-height:200px'><div style='position:fixed'><div class=y style='width:9px;height:9px'></div></div>{}</div>", green(&[50])));
    assert_eq!(printed.parts(GREEN), [(0, 0, 50)]);
    let plan = printed.dump["css_paint_plan"]["pages"].as_array().unwrap();
    let fixed = |page: &Value| page["entries"].as_array().unwrap().iter().filter(|entry| entry["kind"] == "fixed").count();
    assert_eq!(plan.iter().map(fixed).collect::<Vec<_>>(), [0, 1], "it is written on the first page, and repeated on the second");
}

#[test]
fn a_container_with_a_height_has_all_that_is_left_in_the_last_column() {
    // there is no page to go on: a forced break in the last column does not lose what is behind it
    let items = format!("{}<div class=g style='height:10px;break-before:column'></div>", green(&[30, 30]));
    let body = format!("<div style='columns:2;column-gap:0;column-fill:auto;height:30px;overflow:clip'><div style='display:flex;flex-direction:column;height:200px'>{items}</div></div>");
    print("last_column", &body);
}

#[test]
fn the_room_that_a_page_leaves_counts_for_the_height_of_a_container() {
    // the second item has no room on the first page, whose last 50 pixels are a part of the 200
    for style in ["display:flex;flex-direction:column", "display:grid;align-content:start", "display:block"] {
        let printed = print("left_room", &format!("<div class=b style='{style};height:200px'>{}</div>{AFTER}", solid(&[90, 90])));
        assert_eq!(printed.parts(GREEN), [(0, 0, 90), (1, 0, 90)], "{style}");
        assert_eq!(printed.parts(BLUE), [(0, 0, 140), (1, 0, 60)], "{style}");
        assert_eq!(printed.parts(RED), [(1, 60, 10)], "{style}");
    }
    // the same for a greatest height, with lines that wrap
    let items = "<svg style='width:150px;height:90px;background:#0f0'></svg>".repeat(3);
    let printed = print("wraps", &format!("<div class=b style='display:flex;flex-wrap:wrap;max-height:200px'>{items}</div>{AFTER}"));
    assert_eq!(printed.parts(GREEN), [(0, 0, 90), (1, 0, 90), (2, 0, 90)]);
    assert_eq!(printed.parts(BLUE), [(0, 0, 140), (1, 0, 60)]);
}

#[test]
fn a_padding_is_not_cut() {
    // 5 of the 15 pixels of the padding at the bottom would be on the first page: there is no place to break at in it
    let style = "height:125px;padding-bottom:15px";
    let printed = print("bottom", &format!("{}<div class=b style='{style}'>{}</div>{AFTER}", boxes("y", &[10]), solid(&[40; 3])));
    assert_eq!(printed.parts(BLUE), [(0, 10, 130), (1, 0, 15)]);
    assert_eq!(printed.parts(RED), [(1, 15, 10)]);
    // the padding at the top is not left out so that the item has room on the first page
    let style = "display:flex;flex-direction:column;height:200px;padding:8px 0";
    let printed = print("top", &format!("{}<div class=b style='{style}'>{}</div>", boxes("y", &[44]), solid(&[90])));
    assert_eq!(printed.parts(GREEN), [(1, 8, 90)]);
    assert_eq!(printed.parts(BLUE), [(1, 0, 140), (2, 0, 76)]);
}

const TABLE: &str = "<style>table{border-spacing:0}td{padding:0;vertical-align:top}</style>";

#[test]
fn what_sticks_out_of_a_box_is_on_a_page_that_has_room_for_it() {
    let stuck = format!("<div class=b style='height:20px'>{}</div>", solid(&[70]));
    let around = [
        ("block", stuck.clone()),
        ("flex", format!("<div style='display:flex'>{stuck}</div>")),
        ("column", format!("<div style='display:flex;flex-direction:column'>{stuck}</div>")),
        ("cell", format!("{TABLE}<table><tr><td>{stuck}</table>")),
        ("table", format!("{TABLE}<div style='height:20px'><table><tr><td>{stuck}</table></div>")),
        ("grid_in_cell", format!("{TABLE}<table><tr><td><div style='display:grid'>{stuck}</div></table>")),
        ("columns", format!("<div style='columns:1;height:20px'>{stuck}</div>")),
    ];
    for (name, body) in around {
        let printed = print(name, &format!("{}{body}", boxes("y", &[90])));
        assert_eq!(printed.parts(GREEN), [(1, 0, 70)], "{name}");
        assert_eq!(printed.parts(BLUE), [(1, 0, 20)], "{name}");
    }
    // Only what is to be seen needs room. The line is 72 high: the picture is on the baseline, and the font goes 2 below that.
    let card = "<div class=b style='height:70px'><svg width=20 height=70></svg></div>";
    let printed = print("cards", &card.repeat(4));
    assert_eq!(printed.parts(BLUE), [(0, 0, 70), (0, 70, 70), (1, 0, 70), (1, 70, 70)]);
}

#[test]
fn a_box_that_goes_on_in_the_next_column_fills_the_column() {
    let six = format!("<div style='columns:2;column-gap:0'><div class=b>{}</div></div>", solid(&[90; 6]));
    let printed = print("fills", &six);
    assert_eq!(printed.parts(BLUE), [(0, 0, 140), (0, 0, 140), (1, 0, 140), (1, 0, 140), (2, 0, 90), (2, 0, 90)]);
    // balanced columns are not as high as the container
    let style = "columns:2;column-gap:0;height:130px";
    let printed = print("balanced", &format!("<div style='{style}'><div class=b>{}</div></div>", solid(&[60; 3])));
    assert_eq!(printed.parts(BLUE), [(0, 0, 60), (0, 0, 120)]);
    // they are as high as what sticks out of a box in them needs, if they can be: 75 would be enough for the box
    let style = "columns:2;column-gap:0;height:100px";
    let body = format!("<div style='{style}'><div class=b style='height:100px'>{}</div></div>", solid(&[50, 100]));
    let printed = print("needs", &body);
    assert_eq!(printed.parts(GREEN), [(0, 0, 50), (0, 0, 100)]);
    assert_eq!(printed.parts(BLUE), [(0, 0, 100)]);
}

/// CSS 2.1, 17.5.3: the `height` of a table is a least height. (What a `max-height` does is not defined.)
#[test]
fn a_table_is_as_high_as_its_rows() {
    let rows = [70, 90].map(|height| format!("<tr><td>{}", solid(&[height]))).concat();
    for style in ["height:50px", "max-height:50px", "height:100px;break-inside:avoid"] {
        let table = format!("{TABLE}{}<table style='{style}'>{rows}</table>{AFTER}", boxes("y", &[30]));
        let printed = print("table", &table);
        assert_eq!(printed.parts(GREEN), [(0, 30, 70), (1, 0, 90)], "{style}");
        assert_eq!(printed.parts(RED), [(1, 90, 10)], "{style}");
        for display in ["flex;flex-direction:column", "flex", "grid"] {
            let printed = print("item", &format!("{TABLE}<div style='display:{display}'><table style='{style}'>{rows}</table></div>{AFTER}"));
            assert_eq!(printed.parts(GREEN), [(0, 0, 70), (1, 0, 90)], "{display} {style}");
            assert_eq!(printed.parts(RED), [(1, 90, 10)], "{display} {style}");
        }
    }
}

#[test]
fn margins_collapse_through_boxes_with_a_height() {
    // the margin at the top is outside of all three
    let inner = format!("<div class=y style='height:80px'><div class=g style='margin:10px 0;height:90px'></div>{}</div>", boxes("g", &[20]));
    let printed = print("nested", &format!("<div class=b style='height:200px'>{inner}</div>"));
    assert_eq!(printed.parts(BLUE), [(0, 10, 130), (1, 0, 70)]);
    assert_eq!(printed.parts(YELLOW), [(0, 10, 80)]);
    assert_eq!(printed.parts(GREEN), [(0, 10, 90), (0, 110, 20)]);
    // and is truncated behind a break that is not forced
    let inner = "<div class=g style='margin:10px 0;height:100px'></div>";
    let printed = print("truncated", &format!("{}<div class=b style='height:50px'>{inner}</div>{AFTER}", boxes("y", &[50])));
    assert_eq!(printed.parts(GREEN), [(1, 0, 100)]);
    assert_eq!(printed.parts(BLUE), [(1, 0, 50)]);
    assert_eq!(printed.parts(RED), [(1, 50, 10)]);
}

#[test]
fn margins_at_the_end_of_a_page_are_in_no_box() {
    // the margin of the last box is behind all three. The next page has the last box
    let last = "<div class=g style='margin:10px 0;height:110px'></div>";
    for style in ["min-height:300px", ""] {
        let boxes = format!("<div class=b style='{style}'>{}<div style='height:150px'></div>{last}</div>{}", boxes("y", &[50]), solid(&[31]));
        let printed = print("margin_at_the_end", &boxes);
        assert_eq!(printed.parts(BLUE), [(0, 0, 140), (1, 0, 140), (2, 0, 110)], "{style}");
        assert_eq!(printed.parts(GREEN), [(2, 0, 110), (3, 0, 31)], "{style}");
    }
    // a margin below content that sticks out is on the page that the content ends on
    let body = format!("<div style='max-height:150px'><div class=b style='height:50px;margin:5px 0'>{}</div></div>{AFTER}", solid(&[70, 70]));
    let printed = print("margin_below_the_content", &body);
    assert_eq!(printed.parts(GREEN), [(0, 5, 70), (1, 0, 70)]);
    assert_eq!(printed.parts(RED), [(1, 75, 10)]);
}

#[test]
fn a_part_of_an_item_can_be_less_high_than_its_padding() {
    for around in ["flex;flex-direction:column", "flex", "grid", "block"] {
        let item = format!("<div class=b style='height:110px;padding:8px 0'>{}</div>", solid(&[30]));
        let printed = print("part", &format!("{}<div class=y style='display:{around}'>{item}</div>{AFTER}", boxes("g", &[20])));
        // (6 are left of the height, and the padding is not cut)
        assert_eq!(printed.parts(BLUE), [(0, 20, 120), (1, 0, 8)], "{around}");
        assert_eq!(printed.parts(YELLOW), [(0, 20, 120), (1, 0, 8)], "{around}");
        assert_eq!(printed.parts(RED), [(1, 8, 10)], "{around}");
    }
}

#[test]
fn an_item_is_laid_out_with_its_height_on_every_page() {
    // where the second box is depends on the height: on the first page it has no room
    for style in ["display:grid", "display:flex;flex-direction:column;justify-content:space-between"] {
        let item = format!("<div class=b style='{style};height:200px'>{}</div>", solid(&[70, 70]));
        for around in ["flex;flex-direction:column", "flex", "grid"] {
            let printed = print("item_height", &format!("<div style='display:{around}'>{item}</div>"));
            assert_eq!(printed.parts(GREEN), [(0, 0, 70), (1, 0, 70)], "{style} in {around}");
            assert_eq!(printed.parts(BLUE), [(0, 0, 140), (1, 0, 60)], "{style} in {around}");
        }
    }
    let item = format!("<div class=b style='columns:2;column-gap:0;width:100px;height:150px'>{}</div>", solid(&[70, 90, 70]));
    for around in ["block", "flex;flex-direction:column", "flex", "grid"] {
        let printed = print("columns_item", &format!("<div style='display:{around}'>{item}</div>"));
        assert_eq!(printed.parts(GREEN), [(0, 0, 70), (0, 0, 90), (1, 0, 70)], "{around}");
        assert_eq!(printed.parts(BLUE), [(0, 0, 140), (1, 0, 10)], "{around}");
    }
}

#[test]
fn no_float_is_beside_what_is_behind_a_clear() {
    let float = "<div class=y style='float:left;width:20px;height:20px'></div>";
    let tall = |style: &str| format!("<div class=b style='height:200px;{style}'>{}</div>", solid(&[90, 90]));
    let bodies = [
        format!("{float}{}", tall("clear:both")),
        format!("{float}<div style='clear:both'></div>{}", tall("")),
        format!("<div>{float}<div style='clear:both'></div></div>{}", tall("")),
    ];
    for body in bodies {
        let printed = print("clear", &body);
        assert_eq!(printed.parts(GREEN), [(0, 20, 90), (1, 0, 90)], "{body}");
        assert_eq!(printed.parts(BLUE), [(0, 20, 120), (1, 0, 80)], "{body}");
    }
}

#[test]
fn a_box_that_clears_its_floats_is_split() {
    let style = "<style>.c::after{content:'';display:block;clear:both}.f{float:left;width:30px}</style>";
    let float = |height: u32| format!("<div class='f y' style='height:{height}px'></div>");
    // the float is in front of what is split
    let bodies = [
        format!("<div class='b c' style='height:200px'>{}{}</div>", float(20), solid(&[90, 90])),
        format!("<div class=b style='height:200px'><div class=c>{0}{0}</div>{1}</div>", float(20), solid(&[90, 90])),
    ];
    for (body, top) in bodies.into_iter().zip([0, 20]) {
        let printed = print("cleared_in_front", &format!("{style}{body}{AFTER}"));
        assert_eq!(printed.parts(GREEN), [(0, top, 90), (1, 0, 90)], "{body}");
        assert_eq!(printed.parts(BLUE), [(0, 0, 140), (1, 0, 60)], "{body}");
        assert_eq!(printed.parts(YELLOW)[0], (0, 0, 20), "{body}");
        assert_eq!(printed.parts(RED), [(1, 60, 10)], "{body}");
    }
    // the float has no room on the page. (It is 100 below its place then, and nothing around the box is to know of that place)
    let body = format!("{style}<div class='b c' style='height:240px'>{}{}</div><p style='background:#f00'>x</p>", solid(&[90]), float(100));
    let printed = print("cleared_behind", &body);
    assert_eq!(printed.parts(YELLOW), [(1, 0, 100)]);
    assert_eq!(printed.parts(BLUE), [(0, 0, 140), (1, 0, 100)]);
    assert_eq!(printed.parts(RED), [(1, 100, 10)]);
}

/// Boxes in boxes, many of which have a height that is not the one of their content: whatever is in them is printed once, and as
/// a whole. (There are no columns in it: what sticks out of a box in columns that are not split can be cut off.)
#[test]
fn nothing_in_nested_boxes_is_cut_or_lost() {
    /// (xorshift)
    struct Random(u32);

    impl Random {
        fn below(&mut self, end: u32) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            self.0 % end
        }

        fn one<T: Copy>(&mut self, of: &[T]) -> T {
            of[self.below(of.len() as u32) as usize]
        }
    }

    fn nested(random: &mut Random, depth: u32, leaves: &mut Vec<i64>) -> String {
        if depth == 0 || random.below(10) < 3 {
            let height = random.one(&[10, 20, 30, 50, 70, 90]);
            leaves.push(height);
            let index = leaves.len();
            return format!("<svg style='display:block;flex:none;width:12px;height:{height}px;background:rgb(1,0,{index})'></svg>");
        }
        let kids: Vec<String> = (0..=random.below(4)).map(|_| nested(random, depth - 1, leaves)).collect();
        let mut style = String::new();
        if random.below(10) < 6 {
            let property = random.one(&["height", "height", "min-height", "max-height"]);
            style += &format!("{property}:{}px;", random.one(&[20, 50, 80, 110, 150, 200, 300]));
        }
        style += random.one(&["", "", "", "padding:4px 0;", "padding:8px 0;", "margin:5px 0;", "margin:10px 0;", "break-inside:avoid;"]);
        let kinds = ["", "", "display:flex;flex-direction:column;", "display:flex;", "display:grid;grid-template-columns:1fr 1fr;", "table"];
        match random.one(&kinds) {
            "table" => {
                let rows: String = kids.chunks(2).map(|cells| format!("<tr><td>{}", cells.join("<td>"))).collect();
                format!("<table style='{style}'>{rows}</table>")
            }
            display => format!("<div style='{display}{style}'>{}</div>", kids.concat()),
        }
    }

    for seed in 1..=150u32 {
        let (mut random, mut leaves) = (Random(seed.wrapping_mul(0x9e37_79b9)), vec![]);
        let body: String = (0..=random.below(3)).map(|_| nested(&mut random, 3, &mut leaves)).collect();
        if leaves.len() > 255 {
            continue;
        }
        let printed = print("nested_boxes", &format!("{TABLE}{body}"));
        for (index, height) in leaves.into_iter().enumerate() {
            let parts = printed.parts([1, 0, index as u8 + 1]);
            let is_whole = matches!(parts[..], [(_, top, found)] if found == height && top >= 0 && top + height <= 140);
            assert!(is_whole, "seed {seed}: box {} is {parts:?}\n{body}", index + 1);
        }
    }
}

#[test]
fn an_empty_cell_does_not_keep_its_row_together() {
    // (the cell is as high as its row, but nothing is in it that needs the room)
    let lines = "<p class=b>a</p>".repeat(12);
    for empty in ["<td>", "<td><div style='position:absolute'></div>"] {
        let table = |cell: &str| format!("{}<table style='border-spacing:0'><tr>{cell}<td style='padding:0'>{lines}</table>", solid(&[60]));
        let parts = print("empty_cell", &table(empty)).parts(BLUE);
        assert_eq!(parts, print("no_empty_cell", &table("")).parts(BLUE), "{empty}");
        assert_eq!(parts.iter().filter(|part| part.0 == 0).count(), 8, "{empty}: {parts:?}");
    }
    // what sticks out of a box in a cell that is not split does need it
    let sticks_out = format!("<td style='display:flex;padding:0'><div style='height:10px'>{}</div>", solid(&[60]));
    let table = format!("{}<table style='border-spacing:0'><tr>{sticks_out}<td style='padding:0'>{lines}</table>", solid(&[100]));
    assert_eq!(print("sticks_out_of_cell", &table).parts(GREEN), [(0, 0, 100), (1, 0, 60)]);
}

#[test]
fn an_empty_item_has_no_height_of_its_own() {
    // the page ends in the margin behind the content: it is cut off, with an empty item beside it or without one
    let content = format!("<div style='margin-bottom:20px'>{}</div>", solid(&[60, 70]));
    for display in ["display:flex", "display:grid;grid-template-columns:1fr 1fr"] {
        for empty in ["", "<div></div>"] {
            let printed = print("empty_item", &format!("<div class=y style='{display}'>{empty}{content}</div>"));
            assert_eq!(printed.parts(YELLOW), [(0, 0, 140)], "{display} {empty}");
            assert_eq!(printed.parts(GREEN), [(0, 0, 60), (0, 60, 70)], "{display} {empty}");
        }
    }
    // it is as high as an item with a height beside it, on every page, and so is one with content
    for beside in ["<div style='width:20px;height:300px'></div>", "<div style='width:20px;min-height:300px'><p>a</p></div>"] {
        for content in ["", "<p>a</p>"] {
            let printed = print("item_beside_a_height", &format!("<div style='display:flex'><div class=b style='width:20px'>{content}</div>{beside}</div>"));
            assert_eq!(printed.parts(BLUE), [(0, 0, 140), (1, 0, 140), (2, 0, 20)], "{beside} {content}");
        }
    }
    // but one that is alone in its line is as high as the line, and so is one in lines that have a height
    let alone = "<div style='display:grid;grid-template-rows:200px'><div class=b></div></div>";
    assert_eq!(print("empty_item_alone", alone).parts(BLUE), [(0, 0, 140), (1, 0, 60)]);
    let beside = "<div style='display:grid;grid-template-rows:200px;grid-template-columns:1fr 1fr'><div class=b></div><p>a</p></div>";
    assert_eq!(print("empty_item_in_row", beside).parts(BLUE), [(0, 0, 140), (1, 0, 60)]);
}

#[test]
fn a_table_has_a_percentage_of_the_height_of_a_box_that_is_split() {
    let table = |style: &str| format!("<table style='border-spacing:0;{style}'><tr><td class=b style='padding:0'>a<tr><td class=b style='padding:0'>b</table>");
    let halves = [(0, 0, 100), (1, 0, 100)];
    for around in ["", "display:flex", "display:flex;flex-direction:column", "display:grid;grid-template-rows:400px"] {
        for size in ["height:50%", "min-height:50%"] {
            // (a flex or grid container stretches an item that has only a least height)
            if size.starts_with("min") && !around.is_empty() {
                continue;
            }
            let printed = print("percent_table", &format!("<div style='height:400px;{around}'>{}</div>", table(size)));
            assert_eq!(printed.parts(BLUE), halves, "{around} {size}");
        }
    }
    // the same in boxes around everything, which are in the flow of the pages if something in them is a float for the page
    let float = "<div style='float:bottom;height:10px'></div>";
    for float in ["", float] {
        let printed = print("percent_table_in_body", &format!("<body style='height:400px'>{}{float}", table("height:50%")));
        assert_eq!(printed.parts(BLUE), halves, "{float}");
    }
    // a box without a height has none that a percentage could be of
    assert_eq!(print("percent_of_auto", &format!("<div>{}</div>", table("height:50%"))).parts(BLUE), [(0, 0, 10), (0, 10, 10)]);
}

#[test]
fn a_table_is_as_high_as_the_content_of_its_cells() {
    // the `height` of the table and of the cell are less than the 90px of the content, and what follows is behind it
    let cell = "<tr><td style='padding:0;height:30px'><div class=b style='height:90px;width:20px'></div></table><p class=g style='margin:0;flex:none'>x</p>";
    for around in ["", "display:flex;flex-direction:column;height:50px", "display:flex;flex-direction:column;align-items:flex-start"] {
        for size in ["", "height:40px", "max-height:60px", "height:40px;max-height:60px", "min-height:20px"] {
            let printed = print("table_content", &format!("<div style='{around}'><table style='border-spacing:0;{size}'>{cell}</div>"));
            assert_eq!(printed.parts(BLUE), [(0, 0, 90)], "{around} {size}");
            assert_eq!(printed.parts(GREEN), [(0, 90, 10)], "{around} {size}");
        }
    }
}
