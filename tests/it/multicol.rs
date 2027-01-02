//! CSS multi-column layout: a container that is not split over pages and whose content is block
//! flow, with balanced columns.
//!
//! https://www.w3.org/TR/css-multicol-1/
//!
//! The pages are 400px by 600px without margins. The container is a `div` with the id `m` that
//! is 400px wide unless a test says otherwise, and the items are `div`s of 20px height with the
//! ids `i1`, `i2` and so on. All lengths are CSS px. See `docs/pagination.md`.

use crate::common;

use serde_json::Value;

/// One laid out box: the tag, the id, the page and the border box (x, y, width, height in px).
#[derive(Debug)]
struct Item {
    tag: String,
    id: String,
    page: u64,
    rect: [f64; 4],
}

/// A filled rectangle: the page and the box in px.
#[derive(Debug)]
struct Rect {
    page: u64,
    rect: [f64; 4],
    color: [u64; 3],
}

struct Layout {
    items: Vec<Item>,
    rects: Vec<Rect>,
    /// What the program logged at the level `warn`.
    log: String,
}

/// Lays a document out, and checks that no content is cut off at the bottom of a page.
fn layout(name: &str, html: &str) -> Layout {
    let layout = layout_with_cut_off(name, html);
    assert!(
        !layout.log.contains("the content below the page is not printed"),
        "the log has a warning about content that is below its page:\n{}",
        layout.log
    );
    layout
}

/// Lays a document out. Content that is below its page (a box that cannot be split and is taller
/// than a page) is reported in the log.
fn layout_with_cut_off(name: &str, html: &str) -> Layout {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("multicol__{}.html", name));
    let output = dir.join(format!("multicol__{}.pdf", name));
    let dump = dir.join(format!("multicol__{}.json", name));
    std::fs::write(&input, html).unwrap();
    let out = common::umbruch()
        .unwrap()
        .env("RUST_LOG", "warn")
        .args(["--no-system-fonts", "--dump-layout"])
        .arg(&dump)
        .arg(&input)
        .arg(&output)
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{}", log);
    // what the paginator counts for a page is what the page has (test 15, for every test)
    assert!(
        !log.contains("high, but the paginator counted"),
        "the log has a warning about the height of a page:\n{log}"
    );
    let value: Value = serde_json::from_str(&std::fs::read_to_string(dump).unwrap()).unwrap();
    fn walk(node: &Value, items: &mut Vec<Item>) {
        if node["type"] == "element" && node["border_box"].is_object() {
            let b = &node["border_box"];
            let get = |key: &str| b[key].as_f64().unwrap();
            items.push(Item {
                tag: node["tag"].as_str().unwrap().to_owned(),
                id: node["id"].as_str().unwrap_or("").to_owned(),
                page: node["page"].as_u64().unwrap_or(0),
                rect: [get("x"), get("y"), get("width"), get("height")],
            });
        }
        for child in node["children"].as_array().into_iter().flatten() {
            walk(child, items);
        }
    }
    let mut items = vec![];
    walk(&value["document"], &mut items);
    let rects = value["paint"]["rects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|rect| {
            let get = |key: &str| rect[key].as_f64().unwrap();
            let color = |index: usize| rect["color"][index].as_u64().unwrap();
            Rect {
                page: rect["page"].as_u64().unwrap(),
                rect: [get("x"), get("y"), get("width"), get("height")],
                color: [color(0), color(1), color(2)],
            }
        })
        .collect();
    Layout { items, rects, log }
}

impl Layout {
    /// The box with the id.
    fn get(&self, id: &str) -> &Item {
        let found: Vec<&Item> = self.items.iter().filter(|item| item.id == id).collect();
        assert_eq!(found.len(), 1, "there is not exactly one box with the id {id}: {:?}", self.items);
        found[0]
    }

    /// The rectangles of a colour, by page, then top to bottom and left to right.
    fn filled(&self, color: [u64; 3]) -> Vec<&Rect> {
        let mut rects: Vec<&Rect> = self.rects.iter().filter(|rect| rect.color == color).collect();
        rects.sort_by(|a, b| {
            (a.page, a.rect[1], a.rect[0]).partial_cmp(&(b.page, b.rect[1], b.rect[0])).unwrap()
        });
        rects
    }
}

fn assert_close(actual: f64, expected: f64, what: &str) {
    assert!(
        (actual - expected).abs() < 0.02,
        "{what} is {actual}, expected {expected}"
    );
}

/// Asserts the left edge, the top edge and the width of a box.
fn assert_at(layout: &Layout, id: &str, x: f64, y: f64, width: f64) {
    let item = layout.get(id);
    let [ax, ay, aw, _] = item.rect;
    assert_close(ax, x, &format!("x of {id}"));
    assert_close(ay, y, &format!("y of {id}"));
    assert_close(aw, width, &format!("width of {id}"));
}

fn assert_height(layout: &Layout, id: &str, height: f64) {
    assert_close(layout.get(id).rect[3], height, &format!("height of {id}"));
}

/// A document with the pages of the tests.
fn doc(style: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html><style>@page {{ size: 400px 600px; margin: 0 }}
         body {{ margin: 0 }} {style}</style><body>{body}</body>"
    )
}

/// `count` items of 20px, with the ids `i{first}` and so on.
fn items(first: usize, count: usize) -> String {
    (first..first + count)
        .map(|number| format!("<div class=i id=i{number} style=\"height:20px; contain: size\"></div>"))
        .collect()
}

/// A container with the style, and `count` items.
fn container(style: &str, count: usize) -> String {
    format!("<div id=m style=\"{style}\">{}</div>", items(1, count))
}

#[test]
fn the_count_gives_the_columns_their_width() {
    // (400 - 2 * 10) / 3 rounds to 126.6875px on the subpixel grid.
    let layout = layout("count", &doc("", &container("column-count: 3; column-gap: 10px", 6)));
    let width = 126.6875;
    assert_height(&layout, "m", 40.0);
    for (id, column, row) in [("i1", 0, 0), ("i2", 0, 1), ("i3", 1, 0), ("i4", 1, 1), ("i5", 2, 0), ("i6", 2, 1)] {
        assert_at(&layout, id, column as f64 * (width + 10.0), row as f64 * 20.0, width);
    }
    assert_at(&layout, "m", 0.0, 0.0, 400.0);
}

#[test]
fn the_width_gives_the_number_of_columns() {
    // floor((400 + 20) / (100 + 20)) = 3 columns of (400 - 2 * 20) / 3 = 120
    let layout = layout("width", &doc("", &container("column-width: 100px; column-gap: 20px", 3)));
    assert_at(&layout, "i1", 0.0, 0.0, 120.0);
    assert_at(&layout, "i2", 140.0, 0.0, 120.0);
    assert_at(&layout, "i3", 280.0, 0.0, 120.0);
    assert_height(&layout, "m", 20.0);
}

#[test]
fn the_count_is_at_most_what_fits_in_the_width() {
    // min(5, floor(400 / 150)) = 2 columns of 200
    let layout = layout(
        "both",
        &doc("", &container("column-count: 5; column-width: 150px; column-gap: 0", 4)),
    );
    assert_at(&layout, "i1", 0.0, 0.0, 200.0);
    assert_at(&layout, "i2", 0.0, 20.0, 200.0);
    assert_at(&layout, "i3", 200.0, 0.0, 200.0);
    assert_at(&layout, "i4", 200.0, 20.0, 200.0);
    assert_height(&layout, "m", 40.0);
}

#[test]
fn the_shorthand_sets_the_count_and_the_width() {
    // The gap is `normal`, which is 1em = 16px: min(2, floor((400 + 16) / (100 + 16))) = 2
    // columns of (400 - 16) / 2 = 192.
    let shorthand = layout("shorthand", &doc("", &container("columns: 2 100px", 4)));
    assert_at(&shorthand, "i1", 0.0, 0.0, 192.0);
    assert_at(&shorthand, "i3", 208.0, 0.0, 192.0);
    let longhands = layout("longhands", &doc("", &container("column-count: 2; column-width: 100px", 4)));
    for id in ["m", "i1", "i2", "i3", "i4"] {
        assert_eq!(shorthand.get(id).rect, longhands.get(id).rect, "{id}");
    }
    // one of the two values is enough, in either order
    let count = layout("shorthand_count", &doc("", &container("columns: 3; column-gap: 0", 3)));
    assert_at(&count, "i2", 133.3125, 0.0, 133.3125);
    let width = layout("shorthand_width", &doc("", &container("columns: 100px; column-gap: 0", 4)));
    assert_at(&width, "i4", 300.0, 0.0, 100.0);
    let reversed = layout("shorthand_reversed", &doc("", &container("columns: 100px 4; column-gap: 0", 4)));
    assert_at(&reversed, "i4", 300.0, 0.0, 100.0);
}

#[test]
fn auto_columns_are_an_ordinary_block() {
    for (name, style) in [("auto", "columns: auto"), ("auto_both", "column-count: auto; column-width: auto")] {
        let layout = layout(name, &doc("", &container(style, 3)));
        assert_height(&layout, "m", 60.0);
        for (index, id) in ["i1", "i2", "i3"].into_iter().enumerate() {
            assert_at(&layout, id, 0.0, index as f64 * 20.0, 400.0);
        }
    }
}

#[test]
fn a_gap_that_is_normal_is_one_em_in_columns_and_nothing_in_a_grid() {
    let columns = layout(
        "gap_normal",
        &doc("", &container("column-count: 2; column-gap: normal; font-size: 20px", 2)),
    );
    // (400 - 20) / 2 = 190
    assert_at(&columns, "i1", 0.0, 0.0, 190.0);
    assert_at(&columns, "i2", 210.0, 0.0, 190.0);
    // not set at all is `normal`, too
    let unset = layout("gap_unset", &doc("", &container("column-count: 2; font-size: 20px", 2)));
    assert_at(&unset, "i2", 210.0, 0.0, 190.0);
    // a grid keeps a `normal` gap of 0
    let grid = layout(
        "gap_grid",
        &doc("", &container("display: grid; grid-template-columns: 1fr 1fr; column-gap: normal; font-size: 20px", 2)),
    );
    assert_at(&grid, "i1", 0.0, 0.0, 200.0);
    assert_at(&grid, "i2", 200.0, 0.0, 200.0);
}

#[test]
fn a_negative_gap_is_not_valid_and_the_earlier_one_stays() {
    let layout = layout(
        "gap_negative",
        &doc("", &container("column-count: 2; column-gap: 20px; column-gap: -10px", 2)),
    );
    assert_at(&layout, "i1", 0.0, 0.0, 190.0);
    assert_at(&layout, "i2", 210.0, 0.0, 190.0);
}

#[test]
fn the_columns_are_balanced() {
    // five items in two columns: three and two, so the container is 60px high
    let layout = layout("balance", &doc("", &container("column-count: 2; column-gap: 0", 5)));
    assert_height(&layout, "m", 60.0);
    for (id, x, y) in [("i1", 0.0, 0.0), ("i2", 0.0, 20.0), ("i3", 0.0, 40.0), ("i4", 200.0, 0.0), ("i5", 200.0, 20.0)] {
        assert_at(&layout, id, x, y, 200.0);
    }
}

#[test]
fn a_box_that_avoids_a_break_is_not_split_if_the_columns_are_as_high_without_it() {
    // A (20), B (20), C (40, `break-inside: avoid`), D (20): the least height at which the
    // content fits is 60, with [A, B] and [C, D].
    let layout = layout(
        "avoid",
        &doc(
            "",
            "<div id=m style=\"column-count: 2; column-gap: 0\">
             <div id=a style=\"height:20px\"></div><div id=b style=\"height:20px\"></div>
             <div id=c style=\"height:40px; break-inside: avoid\"></div><div id=d style=\"height:20px\"></div></div>",
        ),
    );
    assert_height(&layout, "m", 60.0);
    assert_at(&layout, "a", 0.0, 0.0, 200.0);
    assert_at(&layout, "b", 0.0, 20.0, 200.0);
    assert_at(&layout, "c", 200.0, 0.0, 200.0);
    assert_at(&layout, "d", 200.0, 40.0, 200.0);
}

#[test]
fn a_box_with_content_that_avoids_a_break_inside_stays_in_one_column() {
    // Without `break-inside: avoid-column` the balanced columns would cut C between its two items:
    // [A, B, c1] and [c2, D], 60px high. The columns are 60px high with the avoid, too, but
    // C stays whole: [A, B] and [C, D].
    let body = |style: &str| {
        format!(
            "<div id=m style=\"column-count: 2; column-gap: 0\">
             <div id=a style=\"height:20px; contain: size\"></div><div id=b style=\"height:20px; contain: size\"></div>
             <div id=c style=\"{style}\"><div id=c1 style=\"height:20px; contain: size\"></div><div id=c2 style=\"height:20px; contain: size\"></div></div>
             <div id=d style=\"height:20px; contain: size\"></div></div>"
        )
    };
    let split = layout("avoid_content_off", &doc("", &body("")));
    assert_height(&split, "m", 60.0);
    assert_at(&split, "c1", 0.0, 40.0, 200.0);
    assert_at(&split, "c2", 200.0, 0.0, 200.0);
    let whole = layout("avoid_content", &doc("", &body("break-inside: avoid-column")));
    assert_height(&whole, "m", 60.0);
    assert_at(&whole, "b", 0.0, 20.0, 200.0);
    assert_at(&whole, "c1", 200.0, 0.0, 200.0);
    assert_at(&whole, "c2", 200.0, 20.0, 200.0);
    assert_at(&whole, "d", 200.0, 40.0, 200.0);
}

#[test]
fn a_forced_break_ends_a_column() {
    // the third of four items starts the second column
    let layout_a = layout(
        "forced",
        &doc("#i3 { break-before: column }", &container("column-count: 2; column-gap: 0", 4)),
    );
    assert_height(&layout_a, "m", 40.0);
    assert_at(&layout_a, "i2", 0.0, 20.0, 200.0);
    assert_at(&layout_a, "i3", 200.0, 0.0, 200.0);
    assert_at(&layout_a, "i4", 200.0, 20.0, 200.0);

    // A forced break takes away the freedom to balance: [1] and [2, 3, 4, 5], 80px high.
    let layout_b = layout(
        "forced_unbalanced",
        &doc("#i2 { break-before: column }", &container("column-count: 2; column-gap: 0", 5)),
    );
    assert_height(&layout_b, "m", 80.0);
    assert_at(&layout_b, "i1", 0.0, 0.0, 200.0);
    assert_at(&layout_b, "i2", 200.0, 0.0, 200.0);
    assert_at(&layout_b, "i5", 200.0, 60.0, 200.0);

    // [1, 2, 3, 4] and [5]: the last column does not take more, though both would be less high then
    let late = layout("forced_late", &doc("#i5 { break-before: column }", &container("column-count: 2; column-gap: 0", 5)));
    assert_height(&late, "m", 80.0);
    assert_at(&late, "i4", 0.0, 60.0, 200.0);
    assert_at(&late, "i5", 200.0, 0.0, 200.0);

    // `break-after` on the first item is the same break
    let layout_c = layout(
        "forced_after",
        &doc("#i1 { break-after: column }", &container("column-count: 2; column-gap: 0", 5)),
    );
    assert_height(&layout_c, "m", 80.0);
    assert_at(&layout_c, "i2", 200.0, 0.0, 200.0);
}

#[test]
fn a_break_that_is_to_be_avoided_is_not_taken_if_another_is_possible() {
    // `break-before: avoid-column` on the fourth of four items avoids [1, 2, 3] and [4]. The
    // columns [1, 2] and [3, 4] are the balanced ones anyway, so nothing changes.
    let layout_a = layout(
        "avoid_before_fourth",
        &doc("#i4 { break-before: avoid-column }", &container("column-count: 2; column-gap: 0", 4)),
    );
    assert_height(&layout_a, "m", 40.0);
    assert_at(&layout_a, "i2", 0.0, 20.0, 200.0);
    assert_at(&layout_a, "i3", 200.0, 0.0, 200.0);
    // On the third item it avoids [1, 2] and [3, 4]. [1] and [2, 3, 4] and [1, 2, 3] and [4] are
    // both 60px high; of two ways that are as high, the first column is the fuller one.
    let layout_b = layout(
        "avoid_before_third",
        &doc("#i3 { break-before: avoid-column }", &container("column-count: 2; column-gap: 0", 4)),
    );
    assert_height(&layout_b, "m", 60.0);
    assert_at(&layout_b, "i3", 0.0, 40.0, 200.0);
    assert_at(&layout_b, "i4", 200.0, 0.0, 200.0);
    // `avoid-page` is not about columns
    let layout_c = layout(
        "avoid_page",
        &doc("#i3 { break-before: avoid-page }", &container("column-count: 2; column-gap: 0", 4)),
    );
    assert_height(&layout_c, "m", 40.0);
    assert_at(&layout_c, "i3", 200.0, 0.0, 200.0);
}

#[test]
fn breaks_of_a_level_that_does_not_apply_are_ignored() {
    // A forced page break in a container is a column break, too, and it ends the fragment: the
    // container continues on the next page, with its content balanced there
    // (https://www.w3.org/TR/css-break-3/#forced-breaks).
    let page = layout(
        "page_break_in_columns",
        &doc("#i2 { break-before: page }", &container("column-count: 2; column-gap: 0", 4)),
    );
    assert_eq!(page.get("i1").page, 0);
    assert_height(&page, "m", 20.0);
    assert_eq!(page.get("i2").page, 1);
    assert_at(&page, "i2", 0.0, 0.0, 200.0);
    assert_at(&page, "i3", 0.0, 20.0, 200.0);
    assert_at(&page, "i4", 200.0, 0.0, 200.0);
    // a forced column break outside of a container with columns is like `auto`
    let outside = layout(
        "column_break_outside",
        &doc("#i2 { break-before: column } #i3 { break-after: column }", &items(1, 4)),
    );
    for id in ["i1", "i2", "i3", "i4"] {
        assert_eq!(outside.get(id).page, 0, "{id}");
    }
    assert_at(&outside, "i4", 0.0, 60.0, 400.0);
}

/// Text that fills about 20 lines in a column of 190px.
fn words() -> String {
    "the quick brown fox jumps over the lazy dog ".repeat(14)
}

#[test]
fn the_lines_of_a_paragraph_are_broken_for_the_width_of_a_column() {
    let style = "p { margin: 0; line-height: 20px; font-size: 16px; orphans: 1; widows: 1;
                 background: rgb(0, 128, 0) }";
    let text = words();
    let columns = layout(
        "text",
        &doc(
            style,
            &format!("<div id=m style=\"column-count: 2; column-gap: 20px\"><p id=p>{text}</p></div>"),
        ),
    );
    // the same paragraph in a block as wide as a column, and in one as wide as the page
    let narrow = layout("text_190", &doc(style, &format!("<div style=\"width: 190px\"><p id=p>{text}</p></div>")));
    let wide = layout("text_400", &doc(style, &format!("<div><p id=p>{text}</p></div>")));
    let lines_190 = narrow.get("p").rect[3] / 20.0;
    let lines_400 = wide.get("p").rect[3] / 20.0;
    assert!(lines_190 >= 16.0 && lines_190 != lines_400, "{lines_190} lines for 190px, {lines_400} for 400px");

    let green = columns.filled([0, 128, 0]);
    assert_eq!(green.len(), 2, "one background per column: {green:?}");
    assert_close(green[0].rect[0], 0.0, "x of the first column");
    assert_close(green[1].rect[0], 210.0, "x of the second column");
    for rect in &green {
        assert_close(rect.rect[2], 190.0, "width of a column");
    }
    assert_close(green[0].rect[1], green[1].rect[1], "top of the second column");
    assert!((green[0].rect[3] - green[1].rect[3]).abs() <= 20.0 + 0.01, "{green:?}");
    // the lines of both columns are the lines of the paragraph at 190px
    assert_close((green[0].rect[3] + green[1].rect[3]) / 20.0, lines_190, "lines in both columns");
    // balanced: the first column has the half, rounded up
    assert_close(green[0].rect[3] / 20.0, (lines_190 / 2.0).ceil(), "lines in the first column");
    assert_height(&columns, "m", green[0].rect[3].max(green[1].rect[3]));
}

#[test]
fn a_rule_is_drawn_in_the_middle_of_the_gap() {
    let red = [255, 0, 0];
    let layout_a = layout(
        "rule",
        &doc("", &container("column-count: 2; column-gap: 20px; column-rule: 2px solid rgb(255, 0, 0)", 4)),
    );
    let rules = layout_a.filled(red);
    assert_eq!(rules.len(), 1, "{rules:?}");
    // the first column ends at 190, the gap is from 190 to 210
    assert_close(rules[0].rect[0], 199.0, "x of the rule");
    assert_close(rules[0].rect[1], 0.0, "top of the rule");
    assert_close(rules[0].rect[2], 2.0, "width of the rule");
    assert_close(rules[0].rect[3], 40.0, "height of the rule");
    assert_eq!(rules[0].page, 0);

    // the longhands
    let longhands = layout(
        "rule_longhands",
        &doc(
            "",
            &container(
                "column-count: 2; column-gap: 20px; column-rule-width: 2px; column-rule-style: solid;
                 column-rule-color: rgb(255, 0, 0)",
                4,
            ),
        ),
    );
    assert_eq!(longhands.filled(red).len(), 1);
    assert_close(longhands.filled(red)[0].rect[0], 199.0, "x of the rule of the longhands");

    // three columns of (400 - 2 * 20) / 3 = 120: two rules, in the gaps from 120 and 260
    let layout_b = layout(
        "rule_three",
        &doc("", &container("column-count: 3; column-gap: 20px; column-rule: 2px solid rgb(255, 0, 0)", 6)),
    );
    let rules = layout_b.filled(red);
    assert_eq!(rules.len(), 2, "{rules:?}");
    assert_close(rules[0].rect[0], 129.0, "x of the first rule");
    assert_close(rules[1].rect[0], 269.0, "x of the second rule");
    for rule in &rules {
        assert_close(rule.rect[3], 40.0, "height of a rule");
    }

    // no style, no rule
    let none = layout(
        "rule_none",
        &doc(
            "",
            &container("column-count: 2; column-gap: 20px; column-rule: 2px solid rgb(255, 0, 0); column-rule-style: none", 4),
        ),
    );
    assert!(none.filled(red).is_empty());

    // a gap between two columns that have content only: two items fill two of three columns
    let empty = layout(
        "rule_empty_column",
        &doc("", &container("column-count: 3; column-gap: 20px; column-rule: 2px solid rgb(255, 0, 0)", 2)),
    );
    let rules = empty.filled(red);
    assert_eq!(rules.len(), 1, "{rules:?}");
    assert_close(rules[0].rect[0], 129.0, "x of the rule");
}

#[test]
fn the_rule_of_a_container_in_an_inline_block_moves_with_the_inline_block() {
    let red = [255, 0, 0];
    let layout = layout(
        "rule_inline_block",
        &doc(
            "",
            &format!(
                "<div style=\"height: 100px\"></div><div style=\"padding-left: 50px\">\
                 <div style=\"display: inline-block; width: 200px; vertical-align: top\">{}</div></div>",
                container("column-count: 2; column-gap: 20px; column-rule: 2px solid rgb(255, 0, 0)", 4)
            ),
        ),
    );
    let rules = layout.filled(red);
    assert_eq!(rules.len(), 1, "{rules:?}");
    // the inline-block is at (50, 100), its first column ends at 90 and the gap is from 90 to 110
    assert_close(rules[0].rect[0], 149.0, "x of the rule");
    assert_close(rules[0].rect[1], 100.0, "top of the rule");
    assert_close(rules[0].rect[3], 40.0, "height of the rule");
}

#[test]
fn the_content_after_the_container_follows_it_like_a_block() {
    let layout_a = layout(
        "around",
        &doc(
            "p { margin: 0; height: 20px }",
            &format!(
                "<p id=before></p>{}<p id=after style=\"margin-top: 10px\"></p>",
                container("column-count: 2; column-gap: 0", 4)
            ),
        ),
    );
    assert_at(&layout_a, "before", 0.0, 0.0, 400.0);
    assert_at(&layout_a, "m", 0.0, 20.0, 400.0);
    assert_height(&layout_a, "m", 40.0);
    // 20 + 40 + 10
    assert_at(&layout_a, "after", 0.0, 70.0, 400.0);

    // the padding and the border are around the columns
    let layout_b = layout(
        "edges",
        &doc(
            "",
            &container(
                "box-sizing: border-box; padding: 10px; border: 5px solid black; column-count: 2; column-gap: 10px",
                4,
            ),
        ),
    );
    assert_at(&layout_b, "m", 0.0, 0.0, 400.0);
    // 400 - 2 * 15 = 370, (370 - 10) / 2 = 180
    assert_at(&layout_b, "i1", 15.0, 15.0, 180.0);
    assert_at(&layout_b, "i2", 15.0, 35.0, 180.0);
    assert_at(&layout_b, "i3", 205.0, 15.0, 180.0);
    assert_height(&layout_b, "m", 70.0);
}

#[test]
fn a_container_that_does_not_fit_in_the_rest_of_the_page_moves_to_the_next_page() {
    // 500px of content, then a container of 200px (20 items in two columns), where 100px are left
    let layout_a = layout(
        "pages",
        &doc(
            "",
            &format!(
                "<div id=before style=\"height: 500px\"></div>{}",
                container("column-count: 2; column-gap: 0; break-inside: avoid", 20)
            ),
        ),
    );
    assert_height(&layout_a, "m", 200.0);
    assert_eq!(layout_a.get("before").page, 0);
    assert_eq!(layout_a.get("m").page, 1);
    assert_at(&layout_a, "m", 0.0, 0.0, 400.0);
    assert_eq!(layout_a.get("i1").page, 1);
    assert_eq!(layout_a.get("i20").page, 1);
    assert_at(&layout_a, "i20", 200.0, 180.0, 200.0);

    // a container that fits is on the page
    let layout_b = layout(
        "pages_fit",
        &doc(
            "",
            &format!(
                "<div id=before style=\"height: 300px\"></div>{}",
                container("column-count: 2; column-gap: 0", 20)
            ),
        ),
    );
    assert_eq!(layout_b.get("m").page, 0);
    assert_at(&layout_b, "m", 0.0, 300.0, 400.0);

    // a container that is taller than a page is split over pages: the first fragment is as high
    // as the page, and the content after it is not lost
    let layout_c = layout(
        "pages_tall",
        &doc(
            "",
            &format!(
                "{}<div id=after style=\"height: 20px\"></div>",
                container("column-count: 2; column-gap: 0", 70)
            ),
        ),
    );
    assert_height(&layout_c, "m", 600.0);
    assert_eq!(layout_c.get("m").page, 0);
    assert!(layout_c.get("after").page >= 1);
    assert_eq!(layout_c.get("i70").page, 1);
}

#[test]
fn one_column_is_a_container_with_columns() {
    let layout = layout("one", &doc("", &container("column-count: 1; column-gap: 10px", 3)));
    assert_at(&layout, "m", 0.0, 0.0, 400.0);
    assert_at(&layout, "i1", 0.0, 0.0, 400.0);
    assert_at(&layout, "i3", 0.0, 40.0, 400.0);
    assert_height(&layout, "m", 60.0);
}

#[test]
fn a_container_in_a_column_does_not_panic() {
    let inner = format!("<div id=inner style=\"column-count: 2; column-gap: 0\">{}</div>", items(1, 6));
    let layout = layout(
        "nested",
        &doc(
            "",
            &format!(
                "<div id=m style=\"column-count: 2; column-gap: 0\">
                 <div id=x style=\"height: 20px\"></div>{inner}
                 <div id=y style=\"height: 20px\"></div><div id=z style=\"height: 40px\"></div></div>"
            ),
        ),
    );
    for id in ["m", "inner", "x", "y", "z", "i1", "i6"] {
        layout.get(id);
    }
    // the inner container is as wide as a column
    assert_close(layout.get("inner").rect[2], 200.0, "width of the inner container");
    assert_close(layout.get("i1").rect[2], 100.0, "width of an item of the inner container");
}

#[test]
fn other_properties_of_columns_are_accepted() {
    // `column-fill` is parsed and does not change the layout of a container that is not split,
    // and nothing is reported
    let plain = layout("plain", &doc("", &container("column-count: 2; column-gap: 0", 4)));
    let fill = layout(
        "fill",
        &doc("", &container("column-count: 2; column-gap: 0; column-fill: balance", 4)),
    );
    for id in ["m", "i1", "i2", "i3", "i4"] {
        assert_eq!(plain.get(id).rect, fill.get(id).rect, "{id}");
    }
    assert!(!fill.log.contains("column"), "{}", fill.log);
    let auto = layout("fill_auto", &doc("", &container("column-count: 2; column-gap: 0; column-fill: auto", 4)));
    assert!(!auto.log.contains("column"), "{}", auto.log);
}

#[test]
fn a_spanner_splits_the_columns_into_lines() {
    // i1 is the line in front of the spanner, i2 spans both columns, and i3 and i4 are balanced
    // in the line behind it
    let layout = layout(
        "span",
        &doc("#i2 { column-span: all }", &container("column-count: 2; column-gap: 0", 4)),
    );
    assert_at(&layout, "i1", 0.0, 0.0, 200.0);
    assert_at(&layout, "i2", 0.0, 20.0, 400.0);
    assert_at(&layout, "i3", 0.0, 40.0, 200.0);
    assert_at(&layout, "i4", 200.0, 40.0, 200.0);
    assert_height(&layout, "m", 60.0);
    assert!(!layout.log.contains("column"), "{}", layout.log);
}

#[test]
fn the_margins_of_spanners_collapse_with_each_other_only() {
    // The margins of two spanners next to each other collapse (20px between them); the margin of
    // the box behind a spanner does not collapse with the one of the spanner (10 + 20px).
    let style = "#i2, #i3 { column-span: all; margin: 10px 0 } #i3 { margin-bottom: 10px } #i4 { margin-top: 20px }";
    let layout = layout("span_margins", &doc(style, &container("column-count: 2; column-gap: 0", 5)));
    assert_at(&layout, "i1", 0.0, 0.0, 200.0);
    assert_at(&layout, "i2", 0.0, 30.0, 400.0);
    assert_at(&layout, "i3", 0.0, 60.0, 400.0);
    assert_at(&layout, "i4", 0.0, 110.0, 200.0);
    assert_at(&layout, "i5", 200.0, 90.0, 200.0);
}

#[test]
fn a_spanner_in_a_box_cuts_the_box() {
    // The section is in the line in front of the spanner (with i1) and in the one behind it
    // (with i3); a box that starts a formatting context of its own keeps its spanner in the
    // columns.
    let body = "<div id=m style=\"column-count: 2; column-gap: 0\"><div id=s>
        <div id=i1 style=\"height:20px; contain: size\"></div><div id=i2 style=\"height:20px; contain: size; column-span: all\"></div>
        <div id=i3 style=\"height:20px; contain: size\"></div></div></div>
        <div id=n style=\"column-count: 2; column-gap: 0\"><div style=\"overflow: hidden\">
        <div id=j1 style=\"height:20px; contain: size\"></div><div id=j2 style=\"height:20px; contain: size; column-span: all\"></div>
        </div></div>";
    let layout = layout("span_nested", &doc("", body));
    assert_at(&layout, "i1", 0.0, 0.0, 200.0);
    assert_at(&layout, "i2", 0.0, 20.0, 400.0);
    assert_at(&layout, "i3", 0.0, 40.0, 200.0);
    assert_height(&layout, "m", 60.0);
    // (the box with `overflow: hidden` is split between the columns of n, and j2 is in the
    // second one)
    assert_at(&layout, "j1", 0.0, 60.0, 200.0);
    assert_at(&layout, "j2", 200.0, 60.0, 200.0);
    assert_height(&layout, "n", 20.0);
}

#[test]
fn a_definite_height_keeps_the_height_of_the_container() {
    // the content is balanced within the height: 6 items in 2 columns are 3 and 3 (60px) in a
    // container of 100px
    let layout = layout("definite", &doc("", &container("column-count: 2; column-gap: 0; height: 100px", 6)));
    assert_height(&layout, "m", 100.0);
    assert_at(&layout, "i3", 0.0, 40.0, 200.0);
    assert_at(&layout, "i4", 200.0, 0.0, 200.0);
}

#[test]
fn column_fill_auto_with_a_definite_height_fills_the_columns_in_turn() {
    // 6 items in 2 columns of 100px: 5 in the first, 1 in the second
    let filled = layout(
        "definite_auto",
        &doc("", &container("column-count: 2; column-gap: 0; height: 100px; column-fill: auto", 6)),
    );
    assert_height(&filled, "m", 100.0);
    assert_at(&filled, "i5", 0.0, 80.0, 200.0);
    assert_at(&filled, "i6", 200.0, 0.0, 200.0);
    // without a height, the page is what the columns are filled up to: all is in the first
    let paged = layout("auto_auto", &doc("", &container("column-count: 2; column-gap: 0; column-fill: auto", 6)));
    assert_at(&paged, "i6", 0.0, 100.0, 200.0);
}

#[test]
fn a_break_before_a_spanner_at_the_start_of_a_container_is_a_break_before_the_container() {
    // the inner container starts with a spanner that has a column break before it: the break is
    // one of the outer container, before the inner one
    let layout = layout(
        "spanner_break_propagates",
        &doc(
            "",
            &format!(
                "<div id=m style=\"column-count: 2; column-gap: 0; column-fill: auto; height: 100px\">{}\
                 <div id=n style=\"column-count: 2\"><div id=s style=\"column-span: all; break-before: column; height: 20px\"></div></div></div>",
                items(1, 1)
            ),
        ),
    );
    assert_at(&layout, "i1", 0.0, 0.0, 200.0);
    assert_at(&layout, "n", 200.0, 0.0, 200.0);
    assert_at(&layout, "s", 200.0, 0.0, 200.0);
}

#[test]
fn content_that_does_not_fit_in_the_columns_overflows_below_the_last_one() {
    // 10 items need 100px in two columns, but the container is 60px high: the first column has
    // 3 items and the last one takes the rest, below the container
    let layout = layout("overflow", &doc("", &container("column-count: 2; column-gap: 0; height: 60px", 10)));
    assert_height(&layout, "m", 60.0);
    assert_at(&layout, "i3", 0.0, 40.0, 200.0);
    assert_at(&layout, "i4", 200.0, 0.0, 200.0);
    assert_at(&layout, "i10", 200.0, 120.0, 200.0);
}

#[test]
fn a_link_in_a_column_is_where_the_text_is() {
    // the clickable area of the link is in the second column
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join("multicol__link.html");
    let output = dir.join("multicol__link.pdf");
    std::fs::write(
        &input,
        doc(
            "",
            "<div style=\"column-count: 2; column-gap: 0\">
             <div style=\"height: 20px; break-after: column\">first</div><div style=\"height: 20px\"><a href=\"https://example.com/\">link</a></div></div>",
        ),
    )
    .unwrap();
    let out = common::umbruch().unwrap().args(["--no-system-fonts"]).arg(&input).arg(&output).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let pdf = common::expand_object_streams(&std::fs::read(&output).unwrap());
    let text = String::from_utf8_lossy(&pdf);
    let link = text.find("/Subtype /Link").expect("the PDF has a link annotation");
    // (the keys of the dictionary are in no particular order)
    let window = &text[link.saturating_sub(400)..(link + 400).min(text.len())];
    let start = window.find("/Rect").expect("the annotation has a rectangle");
    let rect: Vec<f64> = window[start..]
        .split(['[', ']'])
        .nth(1)
        .unwrap()
        .split_whitespace()
        .map(|number| number.parse().unwrap())
        .collect();
    // in points, from the left edge of the page: the second column starts at 200px = 150pt
    assert!(rect[0] >= 150.0 - 0.5 && rect[2] <= 300.0 + 0.5, "{rect:?}");
}

// Cases that go beyond the list above.

#[test]
fn a_container_with_one_paragraph_of_text_is_split_into_columns() {
    let style = "#m { line-height: 20px; font-size: 16px; orphans: 1; widows: 1; background: rgb(0, 128, 0) }
                 #r { line-height: 20px; font-size: 16px; width: 190px }";
    let text = words();
    let columns = layout(
        "inline",
        &doc(style, &format!("<div id=m style=\"column-count: 2; column-gap: 20px\">{text}</div>")),
    );
    let narrow = layout("inline_190", &doc(style, &format!("<div id=r>{text}</div>")));
    let lines = narrow.get("r").rect[3] / 20.0;
    // the container is as high as the first column, which has the half of the lines, rounded up
    assert_height(&columns, "m", (lines / 2.0).ceil() * 20.0);
    // and it is one box: one background
    assert_eq!(columns.filled([0, 128, 0]).len(), 1);
}

#[test]
fn a_container_with_padding_and_border_that_has_text_is_as_high_as_its_columns_and_edges() {
    let style = "#m { line-height: 20px; font-size: 16px; orphans: 1; widows: 1; padding: 5px; border: 3px solid black }
                 #r { line-height: 20px; font-size: 16px; width: 186px }";
    let text = words();
    // 400 - 16 = 384 for the columns, (384 - 12) / 2 = 186 for a column
    let columns = layout(
        "inline_edges",
        &doc(style, &format!("<div id=m style=\"column-count: 2; column-gap: 12px\">{text}</div>")),
    );
    let narrow = layout("inline_edges_186", &doc(style, &format!("<div id=r>{text}</div>")));
    let lines = narrow.get("r").rect[3] / 20.0;
    assert_height(&columns, "m", (lines / 2.0).ceil() * 20.0 + 16.0);
}

#[test]
fn a_container_in_a_flex_item_and_in_a_wrapper_has_its_columns_with_others_around_it() {
    // Several containers: the boxes around them are laid out again, so the columns are, too
    let first = "<div id=m0 style=\"column-count: 2; column-gap: 0\"><div class=i></div></div>";
    let flex = "<div style=\"display: flex\" id=fl><div id=flexitem style=\"column-count: 2; column-gap: 0; width: 200px\">
                <div class=i id=f1></div><div class=i id=f2></div><div class=i id=f3></div></div>
                <div class=i id=other style=\"width: 100px\"></div></div>";
    let last = "<div id=wrap><p id=h style=\"height: 20px; contain: size; margin: 0\"></p>
                <div id=m3 style=\"column-count: 2; column-gap: 10px\"><div class=i id=r1></div><div class=i id=r2></div></div></div>
                <p style=\"height: 20px; contain: size; margin: 0\"></p>";
    let layout = layout("around_flex", &doc(".i { height: 20px; contain: size }", &format!("{first}{flex}{last}")));
    assert_at(&layout, "f1", 0.0, 20.0, 100.0);
    assert_at(&layout, "f2", 0.0, 40.0, 100.0);
    assert_at(&layout, "f3", 100.0, 20.0, 100.0);
    assert_height(&layout, "flexitem", 40.0);
    assert_at(&layout, "other", 200.0, 20.0, 100.0);
    assert_at(&layout, "r1", 0.0, 80.0, 195.0);
    assert_at(&layout, "r2", 205.0, 80.0, 195.0);
}

#[test]
fn a_container_in_a_column_has_columns_of_its_own() {
    // [x, the first two boxes beside each other] and [the other two, y]: both columns are 40 high
    let layout = layout(
        "nested_positions",
        &doc(
            "",
            "<div id=m style=\"column-count: 2; column-gap: 0\">
             <div id=x style=\"height: 20px; contain: size\"></div>
             <div id=inner style=\"column-count: 2; column-gap: 0\">
             <div id=n1 style=\"height: 20px; contain: size\"></div><div id=n2 style=\"height: 20px; contain: size\"></div>
             <div id=n3 style=\"height: 20px; contain: size\"></div><div id=n4 style=\"height: 20px; contain: size\"></div></div>
             <div id=y style=\"height: 20px; contain: size\"></div></div>",
        ),
    );
    assert_height(&layout, "m", 40.0);
    assert_at(&layout, "x", 0.0, 0.0, 200.0);
    assert_at(&layout, "inner", 0.0, 20.0, 200.0);
    assert_at(&layout, "n1", 0.0, 20.0, 100.0);
    assert_at(&layout, "n2", 100.0, 20.0, 100.0);
    assert_at(&layout, "n3", 200.0, 0.0, 100.0);
    assert_at(&layout, "n4", 300.0, 0.0, 100.0);
    assert_at(&layout, "y", 200.0, 20.0, 200.0);
}

#[test]
fn a_table_in_a_column_is_split_between_its_rows() {
    let layout = layout(
        "table",
        &doc(
            "table { border-spacing: 0 } td { padding: 0; height: 20px }",
            "<div id=m style=\"column-count: 2; column-gap: 0\"><div id=a style=\"height: 20px\"></div>
             <table id=t style=\"width: 100%\"><tr><td id=c1></td></tr><tr><td id=c2></td></tr></table>
             <div id=b style=\"height: 20px\"></div></div>",
        ),
    );
    // [a, the first row] and [the second row, b]
    assert_at(&layout, "a", 0.0, 0.0, 200.0);
    assert_at(&layout, "t", 0.0, 20.0, 200.0);
    assert_at(&layout, "c1", 0.0, 20.0, 200.0);
    assert_at(&layout, "c2", 200.0, 0.0, 200.0);
    assert_at(&layout, "b", 200.0, 20.0, 200.0);
}

#[test]
fn the_first_column_of_a_container_from_right_to_left_is_at_the_right() {
    let layout = layout(
        "rtl",
        &doc(
            "",
            &container("column-count: 2; column-gap: 20px; direction: rtl; column-rule: 2px solid rgb(255, 0, 0)", 4),
        ),
    );
    assert_at(&layout, "i1", 210.0, 0.0, 190.0);
    assert_at(&layout, "i2", 210.0, 20.0, 190.0);
    assert_at(&layout, "i3", 0.0, 0.0, 190.0);
    assert_at(&layout, "i4", 0.0, 20.0, 190.0);
    assert_close(layout.filled([255, 0, 0])[0].rect[0], 199.0, "x of the rule");
}

#[test]
fn a_vertical_flow_has_no_columns_and_does_not_panic() {
    let layout = layout(
        "vertical",
        &doc("", "<div id=m style=\"column-count: 2; writing-mode: vertical-rl; height: 100px\"><div class=i id=v1 style=\"width: 20px\"></div></div>"),
    );
    layout.get("m");
    layout.get("v1");
}

#[test]
fn the_colour_and_the_gap_can_be_relative() {
    // `currentcolor` is the text colour, and a percentage is of the width: 10% of 400 = 40
    let layout = layout(
        "relative",
        &doc(
            "",
            &container(
                "column-count: 2; column-gap: 10%; color: rgb(0, 0, 255); column-rule: 4px solid currentcolor",
                4,
            ),
        ),
    );
    assert_at(&layout, "i1", 0.0, 0.0, 180.0);
    assert_at(&layout, "i3", 220.0, 0.0, 180.0);
    let rules = layout.filled([0, 0, 255]);
    assert_eq!(rules.len(), 1);
    assert_close(rules[0].rect[0], 198.0, "x of the rule");
    assert_close(rules[0].rect[2], 4.0, "width of the rule");
}

#[test]
fn margins_at_the_top_of_a_column_go_and_the_ones_in_the_middle_stay() {
    // Four items of 20px with a margin of 10px above and below. The first column keeps the margin at
    // the start of the container: 10 + 20 + 10 + 20 = 60 (the margin at its end goes). The second
    // starts with its box: 20 + 10 + 20 = 50.
    let layout = layout(
        "margins",
        &doc(
            ".i { margin: 10px 0 }",
            "<div id=m style=\"column-count: 2; column-gap: 0\">
             <div class=i id=i1 style=\"height: 20px\"></div><div class=i id=i2 style=\"height: 20px\"></div>
             <div class=i id=i3 style=\"height: 20px\"></div><div class=i id=i4 style=\"height: 20px\"></div></div>",
        ),
    );
    assert_height(&layout, "m", 60.0);
    assert_at(&layout, "i1", 0.0, 10.0, 200.0);
    assert_at(&layout, "i2", 0.0, 40.0, 200.0);
    assert_at(&layout, "i3", 200.0, 0.0, 200.0);
    assert_at(&layout, "i4", 200.0, 30.0, 200.0);
}

#[test]
fn orphans_and_widows_keep_the_lines_of_a_paragraph_together_in_columns() {
    let style = "p { margin: 0; line-height: 20px; font-size: 16px; background: rgb(0, 128, 0) }";
    let lines = |count: usize| vec!["line"; count].join("<br>");
    // five lines are three and two
    let five = layout(
        "widows_five",
        &doc(style, &format!("<div id=m style=\"column-count: 2; column-gap: 0\"><p>{}</p></div>", lines(5))),
    );
    let green = five.filled([0, 128, 0]);
    assert_eq!(green.len(), 2);
    assert_close(green[0].rect[3], 60.0, "height of the first part");
    assert_close(green[1].rect[3], 40.0, "height of the second part");
    // three lines cannot be cut: two lines would be left on one of the columns, and the last
    // has to be one
    let three = layout(
        "widows_three",
        &doc(style, &format!("<div id=m style=\"column-count: 2; column-gap: 0\"><p>{}</p></div>", lines(3))),
    );
    assert_eq!(three.filled([0, 128, 0]).len(), 1);
    assert_height(&three, "m", 60.0);
}

#[test]
fn a_box_that_is_cut_between_columns_has_the_border_of_its_parts() {
    // a box of three items with a border and a padding of 5px is cut after its second item
    let layout = layout(
        "cut_box",
        &doc(
            "",
            "<div id=m style=\"column-count: 2; column-gap: 0\"><div id=b style=\"border: 5px solid rgb(0, 0, 255); padding: 5px; background: rgb(0, 128, 0)\">
             <div class=i style=\"height: 20px\"></div><div class=i style=\"height: 20px\"></div><div class=i style=\"height: 20px\"></div>
             <div class=i style=\"height: 20px\"></div></div></div>",
        ),
    );
    // 80px of content and 20px of edges are 100 in all, 50 in each column: the first part has the
    // top border and padding (10) and two items (40), the second two items and the bottom edges
    let green = layout.filled([0, 128, 0]);
    assert_eq!(green.len(), 2, "{green:?}");
    assert_close(green[0].rect[0], 0.0, "x of the first part");
    assert_close(green[1].rect[0], 200.0, "x of the second part");
    assert_close(green[1].rect[1], 0.0, "top of the second part");
    // no border at the cut: the first part has no bottom border and the second no top border
    let blue = layout.filled([0, 0, 255]);
    let horizontal: Vec<&&Rect> = blue.iter().filter(|rect| rect.rect[2] > 100.0).collect();
    assert_eq!(horizontal.len(), 2, "one top and one bottom border: {blue:?}");
}

/// The log of a box that cannot be split and is taller than a page: it overflows its page, and the
/// part of it that is below the page is not printed. A container that can be split over its columns
/// and pages does not lose content (see the tests below), so the box here is one item that is taller
/// than a page.
#[test]
fn a_box_taller_than_a_page_in_a_container_says_that_its_content_is_cut_off() {
    let layout = layout_with_cut_off(
        "tall_warning",
        &doc("", "<div id=m style=\"column-count: 2\"><div id=tall style=\"height: 800px; contain: size\"></div></div>"),
    );
    assert!(
        layout.log.contains("the content below the page is not printed"),
        "no warning about the cut content in the log:\n{}",
        layout.log
    );
    // the box is on the page, and it is as tall as it is
    assert_height(&layout, "tall", 800.0);
    assert_eq!(layout.get("tall").page, 0);
}

// A container that is split over pages. These tests describe what step 3 of the multi-column
// order of work in `docs/pagination.md` has to do. Today a container taller than a page is one
// box, balanced over its whole content: its columns are as tall as the content allows, and the
// part of them that is below the page is lost.

/// Asserts the page and the top left corner of a box.
fn assert_on(layout: &Layout, id: &str, page: u64, x: f64, y: f64) {
    let item = layout.get(id);
    assert_eq!(item.page, page, "page of {id}");
    assert_close(item.rect[0], x, &format!("x of {id}"));
    assert_close(item.rect[1], y, &format!("y of {id}"));
}

#[test]
fn no_content_of_a_tall_container_is_below_its_page() {
    // 100 items of 20px in two columns are 2000px of content on pages that are 600px high
    let layout = layout("tall_invariant", &doc("", &container("column-count: 2", 100)));
    for number in 1..=100 {
        let item = layout.get(&format!("i{number}"));
        assert!(
            item.rect[1] + item.rect[3] <= 600.0 + 0.01,
            "i{number} ends at {} on page {}, below the page",
            item.rect[1] + item.rect[3],
            item.page
        );
        assert!(item.page <= 1, "i{number} is on page {}, there should be two pages", item.page);
    }
}

#[test]
fn the_columns_of_every_page_are_filled_in_turn_with_column_fill_auto() {
    // a page holds 30 items per column and 60 per page
    let layout = layout(
        "fill_auto_pages",
        &doc(
            "",
            &format!(
                "{}<p id=after style=\"margin:0;height:20px\"></p>",
                container("column-count: 2; column-gap: 0; column-fill: auto", 100)
            ),
        ),
    );
    assert_on(&layout, "i1", 0, 0.0, 0.0);
    assert_on(&layout, "i30", 0, 0.0, 580.0);
    assert_on(&layout, "i31", 0, 200.0, 0.0);
    assert_on(&layout, "i60", 0, 200.0, 580.0);
    assert_on(&layout, "i61", 1, 0.0, 0.0);
    assert_on(&layout, "i90", 1, 0.0, 580.0);
    // the last page is not balanced: the second column has what the first one cannot hold
    assert_on(&layout, "i91", 1, 200.0, 0.0);
    assert_on(&layout, "i100", 1, 200.0, 180.0);
    // the first column of the last page is full, so the container is as high as the page
    assert_on(&layout, "after", 2, 0.0, 0.0);
}

#[test]
fn only_the_last_page_of_a_container_is_balanced() {
    // the columns are balanced by default: the pages before the last are full all the same
    let layout = layout(
        "balance_last_page",
        &doc(
            "",
            &format!(
                "{}<p id=after style=\"margin:0;height:20px\"></p>",
                container("column-count: 2; column-gap: 0", 100)
            ),
        ),
    );
    assert_on(&layout, "i30", 0, 0.0, 580.0);
    assert_on(&layout, "i31", 0, 200.0, 0.0);
    assert_on(&layout, "i60", 0, 200.0, 580.0);
    // 40 items are left for the last page: 20 in each column
    assert_on(&layout, "i61", 1, 0.0, 0.0);
    assert_on(&layout, "i80", 1, 0.0, 380.0);
    assert_on(&layout, "i81", 1, 200.0, 0.0);
    assert_on(&layout, "i100", 1, 200.0, 380.0);
    // the container ends where its balanced columns end
    assert_on(&layout, "after", 1, 0.0, 400.0);
}

#[test]
fn the_first_page_of_a_container_is_as_high_as_the_rest_of_the_page() {
    // 100px of content in front of the container leave 500px: 25 items per column
    let layout = layout(
        "first_fragment",
        &doc(
            "",
            &format!(
                "<div style=\"height:100px\"></div>{}",
                container("column-count: 2; column-gap: 0; column-fill: auto", 100)
            ),
        ),
    );
    assert_on(&layout, "i1", 0, 0.0, 100.0);
    assert_on(&layout, "i25", 0, 0.0, 580.0);
    assert_on(&layout, "i26", 0, 200.0, 100.0);
    assert_on(&layout, "i50", 0, 200.0, 580.0);
    // the next page has the full height again
    assert_on(&layout, "i51", 1, 0.0, 0.0);
    assert_on(&layout, "i80", 1, 0.0, 580.0);
}

#[test]
fn a_forced_page_break_in_a_container_ends_the_page() {
    // ten items fill part of the first column; the item with the break starts the next page
    let body = format!(
        "<div id=m style=\"column-count: 2; column-fill: auto\">{}\
         <div class=i id=i11 style=\"height:20px;break-before:page\"></div>{}</div>",
        items(1, 10),
        items(12, 9)
    );
    let layout = layout("forced_page", &doc("", &body));
    assert_on(&layout, "i10", 0, 0.0, 180.0);
    assert_on(&layout, "i11", 1, 0.0, 0.0);
    assert_on(&layout, "i20", 1, 0.0, 180.0);
}

// More about a container that is split over pages.

#[test]
fn a_container_that_starts_in_the_middle_of_a_page_ends_in_the_middle_of_another() {
    // 100px of content, then 70 items in two columns without a gap: 500px are left on the first
    // page (25 items per column), the second page has the last 20 items balanced (10 and 10),
    // and the paragraph after the container is under them
    let layout = layout(
        "mid_to_mid",
        &doc(
            "",
            &format!(
                "<div id=top style=\"height:100px\"></div>{}<p id=after style=\"margin:0;height:20px\"></p>",
                container("column-count: 2; column-gap: 0", 70)
            ),
        ),
    );
    assert_on(&layout, "i1", 0, 0.0, 100.0);
    assert_on(&layout, "i25", 0, 0.0, 580.0);
    assert_on(&layout, "i26", 0, 200.0, 100.0);
    assert_on(&layout, "i50", 0, 200.0, 580.0);
    assert_on(&layout, "i51", 1, 0.0, 0.0);
    assert_on(&layout, "i60", 1, 0.0, 180.0);
    assert_on(&layout, "i61", 1, 200.0, 0.0);
    assert_on(&layout, "i70", 1, 200.0, 180.0);
    assert_on(&layout, "after", 1, 0.0, 200.0);
    // the container is one box that starts on the first page and is as high as the rest of it
    assert_on(&layout, "m", 0, 0.0, 100.0);
    assert_height(&layout, "m", 500.0);
}

#[test]
fn two_containers_in_a_row_follow_each_other() {
    // the first container is 40 items (balanced in the first page: 30 and 10 are not, 20 and
    // 20 are: it fits), the second starts where it ends and is split over two pages
    let first = "<div id=m1 style=\"column-count: 2; column-gap: 0\">".to_owned() + &items(1, 40) + "</div>";
    let second = "<div id=m2 style=\"column-count: 2; column-gap: 0\">".to_owned() + &items(41, 80) + "</div>";
    let layout = layout("two", &doc("", &format!("{first}{second}")));
    // the first: 20 items per column, 400px high
    assert_on(&layout, "i20", 0, 0.0, 380.0);
    assert_on(&layout, "i21", 0, 200.0, 0.0);
    assert_height(&layout, "m1", 400.0);
    // the second starts at 400 and has 200px on the first page: 10 items per column
    assert_on(&layout, "i41", 0, 0.0, 400.0);
    assert_on(&layout, "i50", 0, 0.0, 580.0);
    assert_on(&layout, "i51", 0, 200.0, 400.0);
    assert_on(&layout, "i60", 0, 200.0, 580.0);
    // 60 items are left (page 1, full: 30 and 30), and none for a third page
    assert_on(&layout, "i61", 1, 0.0, 0.0);
    assert_on(&layout, "i90", 1, 0.0, 580.0);
    assert_on(&layout, "i91", 1, 200.0, 0.0);
    assert_on(&layout, "i120", 1, 200.0, 580.0);
}

#[test]
fn a_paragraph_after_a_container_is_split_over_the_pages_that_follow() {
    // a container of 4 items (80px), then a paragraph of 40 lines of 20px: 26 lines fit on the
    // first page and 14 on the second
    let lines = vec!["line"; 40].join("<br>");
    let layout = layout(
        "then_paragraph",
        &doc(
            "p { margin: 0; line-height: 20px; font-size: 16px; background: rgb(0, 128, 0) }",
            &format!("{}<p id=p>{lines}</p>", container("column-count: 2; column-gap: 0", 8)),
        ),
    );
    // 8 items in two columns are 80px
    assert_height(&layout, "m", 80.0);
    let green = layout.filled([0, 128, 0]);
    assert_eq!(green.len(), 2, "{green:?}");
    assert_eq!((green[0].page, green[1].page), (0, 1));
    assert_close(green[0].rect[1], 80.0, "top of the first part of the paragraph");
    assert_close(green[0].rect[3], 520.0, "height of the first part (26 lines)");
    assert_close(green[1].rect[3], 280.0, "height of the second part (14 lines)");
}

#[test]
fn a_box_with_a_background_is_cut_between_columns_and_pages() {
    // A box of 70 items with padding and a border, in the first and only column of a container with
    // two columns: it is cut after 29 items in the first column, after 29 in the second
    // (the border and the padding of 15px are on the first column), and goes on over the page break
    let layout = layout(
        "cut_pages",
        &doc(
            "",
            &format!(
                "<div id=m style=\"column-count: 2; column-gap: 0\"><div id=b style=\"border: 5px solid rgb(0, 0, 255); padding: 10px; background: rgb(0, 128, 0)\">{}</div></div>",
                items(1, 100)
            ),
        ),
    );
    // the columns are 200 wide: the box is 200 wide in each of them; page 0 has two parts of the
    // box (one per column), page 1 has two more (or a part and the end of it)
    let green = layout.filled([0, 128, 0]);
    let on_page = |page: u64| green.iter().filter(|rect| rect.page == page).collect::<Vec<_>>();
    assert_eq!(on_page(0).len(), 2, "{green:?}");
    assert_eq!(on_page(1).len(), 2, "{green:?}");
    // the first part has the top edges (15) and 585 of content, which ends at the bottom of the page
    let first = on_page(0)[0];
    assert_close(first.rect[0], 0.0, "x of the first part");
    assert_close(first.rect[1], 0.0, "top of the first part");
    // no border at the cuts: the box has a top border on the first part and a bottom border on the
    // last one, and a left and a right border on every part
    let blue = layout.filled([0, 0, 255]);
    let horizontal: Vec<_> = blue.iter().filter(|rect| rect.rect[2] > rect.rect[3]).collect();
    assert_eq!(horizontal.len(), 2, "one top and one bottom border: {blue:?}");
    let vertical = blue.len() - horizontal.len();
    assert_eq!(vertical, 8, "two sides of four parts: {blue:?}");
}

#[test]
fn the_rules_of_a_container_are_drawn_in_every_fragment() {
    let red = [255, 0, 0];
    let layout = layout(
        "rules_pages",
        &doc("", &container("column-count: 2; column-gap: 20px; column-rule: 2px solid rgb(255, 0, 0)", 100)),
    );
    let rules = layout.filled(red);
    // a rule per page: between two columns that have content on it
    assert_eq!(rules.len(), 2, "{rules:?}");
    assert_eq!((rules[0].page, rules[1].page), (0, 1));
    assert_close(rules[0].rect[0], 199.0, "x of the rule on the first page");
    assert_close(rules[0].rect[3], 600.0, "height of the rule on the first page");
    // the last page is balanced: 20 items per column
    assert_close(rules[1].rect[3], 400.0, "height of the rule on the last page");
}

#[test]
fn a_rule_is_not_drawn_where_the_last_fragment_has_one_column() {
    // 62 items: 60 on the first page, two on the second, balanced as one and one; with `auto`
    // they are in the first column only
    let red = [255, 0, 0];
    let style = "column-count: 2; column-gap: 20px; column-rule: 2px solid rgb(255, 0, 0)";
    let balanced = layout("rules_last", &doc("", &container(style, 62)));
    assert_eq!(balanced.filled(red).len(), 2);
    let auto = layout("rules_last_auto", &doc("", &container(&format!("{style}; column-fill: auto"), 62)));
    assert_eq!(auto.filled(red).len(), 1);
    assert_on(&auto, "i62", 1, 0.0, 20.0);
}

#[test]
fn a_link_in_a_column_on_the_second_page_is_where_the_text_is() {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join("multicol__link_second_page.html");
    let output = dir.join("multicol__link_second_page.pdf");
    // The link is in the fifth item of the first column of the second page (60 items fit on the first
    // page), 80px = 60pt below the top.
    std::fs::write(
        &input,
        doc(
            "",
            &format!(
                "<div style=\"column-count: 2; column-gap: 0\">{}<div style=\"height: 20px\"><a href=\"https://example.com/\">link</a></div>{}</div>",
                items(1, 64),
                items(66, 10)
            ),
        ),
    )
    .unwrap();
    let out = common::umbruch().unwrap().args(["--no-system-fonts"]).arg(&input).arg(&output).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let pdf = common::expand_object_streams(&std::fs::read(&output).unwrap());
    let text = String::from_utf8_lossy(&pdf);
    let link = text.find("/Subtype /Link").expect("the PDF has a link annotation");
    let window = &text[link.saturating_sub(400)..(link + 400).min(text.len())];
    let start = window.find("/Rect").expect("the annotation has a rectangle");
    let rect: Vec<f64> = window[start..]
        .split(['[', ']'])
        .nth(1)
        .unwrap()
        .split_whitespace()
        .map(|number| number.parse().unwrap())
        .collect();
    // in points, from the bottom left corner of a page that is 300pt by 450pt: in the first column,
    // between 60pt and 75pt from the top
    assert!(rect[0] >= -0.5 && rect[2] <= 150.0 + 0.5, "{rect:?}");
    assert!(rect[3] <= 450.0 - 60.0 + 0.5 && rect[3] >= 450.0 - 75.0, "{rect:?}");
    // the annotation is on the second page: it is in the dictionary of the second page
    let annots = text.find("/Annots").expect("a page has annotations");
    let pages_before = text[..annots]
        .match_indices("/Type /Page")
        .filter(|(at, _)| text.as_bytes()[at + "/Type /Page".len()] != b's')
        .count();
    assert_eq!(pages_before, 2, "the annotation is on the second page");
}

#[test]
fn a_box_that_avoids_a_break_moves_to_the_next_column_and_to_the_next_page() {
    // 28 items fill 560px of the first column, where a box of 60px (two items of 30px, with
    // `break-inside: avoid`) does not fit: it is the start of the second column, with 27 items under
    // it (60 + 540 = 600). The next such box starts the next page.
    let boxed = |id: &str| {
        format!(
            "<div id={id} style=\"break-inside: avoid\"><div style=\"height:30px\"></div><div style=\"height:30px\"></div></div>"
        )
    };
    let body = format!(
        "<div id=m style=\"column-count: 2; column-gap: 0\">{}{}{}{}{}</div>",
        items(1, 28),
        boxed("b"),
        items(29, 27),
        boxed("c"),
        items(56, 3)
    );
    let layout = layout("avoid_pages", &doc("", &body));
    assert_on(&layout, "i28", 0, 0.0, 540.0);
    assert_on(&layout, "b", 0, 200.0, 0.0);
    assert_on(&layout, "i29", 0, 200.0, 60.0);
    assert_on(&layout, "i55", 0, 200.0, 580.0);
    assert_on(&layout, "c", 1, 0.0, 0.0);
    // the last page is balanced: the box (60px) is the first column and the three items (60px)
    // are the second
    assert_on(&layout, "i56", 1, 200.0, 0.0);
}

#[test]
fn widows_and_orphans_hold_at_the_end_of_the_last_column_of_a_page() {
    // A paragraph of 61 lines of 20px is 30 lines in each column of a page and one line more.
    // That line would be a widow on the next page, so the second column has 29 lines and the
    // next page has two.
    let style = "p { margin: 0; line-height: 20px; font-size: 16px; background: rgb(0, 128, 0) }";
    let lines = vec!["line"; 61].join("<br>");
    let layout = layout(
        "widows_pages",
        &doc(style, &format!("<div id=m style=\"column-count: 2; column-gap: 0\"><p>{lines}</p></div>")),
    );
    let green = layout.filled([0, 128, 0]);
    assert_eq!(green.len(), 3, "{green:?}");
    // (the part in the second column reaches the bottom of the page: it goes on)
    assert_eq!((green[0].page, green[1].page, green[2].page), (0, 0, 1));
    assert_close(green[0].rect[3], 600.0, "height of the first column");
    assert_close(green[1].rect[3], 600.0, "height of the second column (29 lines and the end of the page)");
    assert_close(green[2].rect[3], 40.0, "height of the two lines on the second page");
    // and one line on the first page less than a column could take (a paragraph of 59 lines does
    // not leave a widow behind it: it has 30 and 29 and is balanced on its own page)
}

#[test]
fn orphans_hold_where_a_container_starts_at_the_bottom_of_a_page() {
    // A paragraph of 6 lines that follows content of 560px: only two lines fit in the first
    // column, so a container of two columns has room for four lines (two and two) on the first
    // page, and three on the second page
    let style = "p { margin: 0; line-height: 20px; font-size: 16px; background: rgb(0, 128, 0) }";
    let lines = vec!["line"; 6].join("<br>");
    let layout = layout(
        "bottom_start",
        &doc(
            style,
            &format!(
                "<div style=\"height:560px\"></div><div id=m style=\"column-count: 2; column-gap: 0; column-fill: auto\"><p>{lines}</p></div>"
            ),
        ),
    );
    let green = layout.filled([0, 128, 0]);
    // two lines in each of the columns on the first page (the widow of the third and fourth is not
    // one: two lines are left), and two on the next
    assert_eq!(green.len(), 3, "{green:?}");
    assert_close(green[0].rect[3], 40.0, "the first column");
    assert_eq!(green[2].page, 1);
}

#[test]
fn balance_all_balances_a_fragment_that_ends_at_a_forced_page_break() {
    // ten items, a forced page break, ten items: the first fragment has ten items, and the break ends
    // it. With `balance` the columns of that fragment are filled in turn (all ten fit in the
    // first one). With `balance-all` they are balanced (five and five).
    let body = |fill: &str| {
        format!(
            "<div id=m style=\"column-count: 2; column-gap: 0; column-fill: {fill}\">{}\
             <div class=i id=i11 style=\"height:20px;break-before:page\"></div>{}</div>",
            items(1, 10),
            items(12, 9)
        )
    };
    let balance = layout("forced_balance", &doc("", &body("balance")));
    assert_on(&balance, "i10", 0, 0.0, 180.0);
    assert_on(&balance, "i11", 1, 0.0, 0.0);
    // (the last fragment is balanced: ten items are five and five)
    assert_on(&balance, "i16", 1, 200.0, 0.0);
    let all = layout("forced_balance_all", &doc("", &body("balance-all")));
    assert_on(&all, "i6", 0, 200.0, 0.0);
    assert_on(&all, "i10", 0, 200.0, 80.0);
    assert_height(&all, "m", 100.0);
    assert_on(&all, "i11", 1, 0.0, 0.0);
    assert_on(&all, "i16", 1, 200.0, 0.0);
}

#[test]
fn floats_that_wait_at_a_forced_page_break_are_on_the_pages_after_it() {
    // ten items, four floats of 250px and a forced page break: not all of the floats fit on the first
    // page. Each of them is on one page, and none is behind the page of the item after the break.
    let float = "<div class=f style=\"float: top; height: 250px; background: rgb(0, 128, 0)\"></div>";
    for fill in ["balance-all", "balance", "auto"] {
        let body = format!(
            "<div id=m style=\"column-count: 2; column-gap: 0; column-fill: {fill}\">{}{}\
             <div class=i id=i11 style=\"height:20px;break-before:page\"></div>{}</div>",
            items(1, 10),
            float.repeat(4),
            items(12, 3)
        );
        let layout = layout(&format!("waiting_floats_{fill}"), &doc("", &body));
        let floats = layout.filled([0, 128, 0]);
        assert_eq!(floats.len(), 4, "{fill}: {floats:?}");
        let last = floats.iter().map(|float| float.page).max().unwrap();
        assert!(last > 0 && last <= layout.get("i11").page, "{fill}: {floats:?}");
        assert_eq!(layout.get("i10").page, 0, "{fill}");
    }
}

#[test]
fn floats_that_do_not_fit_on_the_last_page_of_a_container_go_on_on_the_next_one() {
    // a container that ends with more floats than its page has room for: two of 250px fit in a column
    // of 600px. All of them are inside a page, and the item behind the container comes after them.
    let float = "<div class=f style=\"float: top; height: 250px; background: rgb(0, 128, 0)\"></div>";
    for fill in ["balance", "balance-all", "auto"] {
        for (count, pages) in [(3, 1), (4, 2), (7, 2), (9, 3)] {
            let body = format!(
                "<div id=m style=\"column-count: 2; column-gap: 0; column-fill: {fill}\">{}{}</div>\
                 <div class=i id=after style=\"height:20px\"></div>",
                items(1, 2),
                float.repeat(count),
            );
            let layout = layout(&format!("floats_at_the_end_{fill}_{count}"), &doc("", &body));
            let floats = layout.filled([0, 128, 0]);
            assert_eq!(floats.len(), count, "{fill}: {floats:?}");
            for float in &floats {
                let [x, y, width, height] = float.rect;
                assert!(x > -0.5 && x + width < 400.5 && y > -0.5 && y + height < 600.5, "{fill}, {count}: {float:?}");
            }
            let last = floats.iter().map(|float| float.page).max().unwrap();
            assert_eq!(last + 1, pages, "{fill}, {count}: {floats:?}");
            assert_eq!(layout.get("i1").page, 0, "{fill}, {count}");
            assert_eq!(layout.get("after").page, last, "{fill}, {count}");
        }
    }
}

#[test]
fn the_padding_and_the_border_of_a_container_are_on_its_first_and_last_fragment() {
    // 100 items in two columns with 10px of padding and a border of 5px on all sides: the content
    // width is 370, a column 185 (no gap). The first page has 585px for the columns: 29 items per
    // column. The last page has 42 items left, balanced: 21 in each, 420px, with the edges of 15px
    // at the bottom, and no top edge
    let layout = layout(
        "edges_pages",
        &doc(
            "",
            &container(
                "column-count: 2; column-gap: 0; padding: 10px; border: 5px solid rgb(0, 0, 255); \
                 background: rgb(0, 128, 0)",
                100,
            ),
        ),
    );
    assert_on(&layout, "i1", 0, 15.0, 15.0);
    assert_on(&layout, "i29", 0, 15.0, 15.0 + 28.0 * 20.0);
    assert_on(&layout, "i30", 0, 200.0, 15.0);
    assert_on(&layout, "i59", 1, 15.0, 0.0);
    assert_on(&layout, "i100", 1, 200.0, 20.0 * 20.0);
    let green = layout.filled([0, 128, 0]);
    assert_eq!(green.len(), 2, "{green:?}");
    // the box reaches the bottom of the first page, and ends after the 15px of edge on the last
    assert_close(green[0].rect[1] + green[0].rect[3], 600.0, "bottom of the first fragment");
    assert_close(green[1].rect[1], 0.0, "top of the second fragment");
    assert_close(green[1].rect[3], 420.0 + 15.0, "height of the second fragment");
    // a top and a left and right border on the first page, a bottom, a left and a right one on the second
    let blue = layout.filled([0, 0, 255]);
    let horizontal: Vec<_> = blue.iter().filter(|rect| rect.rect[2] > rect.rect[3]).collect();
    assert_eq!(horizontal.len(), 2, "{blue:?}");
    assert_eq!((horizontal[0].page, horizontal[1].page), (0, 1));
    assert_close(horizontal[0].rect[1], 0.0, "top border");
    assert_close(horizontal[1].rect[1], 435.0 - 5.0, "bottom border");
}

#[test]
fn an_article_that_fills_every_page_has_as_many_pages_as_its_content_needs() {
    // 590 items of 20px in two columns of 30 items: ten pages with 59 items and a last one that has
    // the rest. The container is the only content, so no page has anything else.
    let layout = layout("ten_pages", &doc("", &container("column-count: 2; column-gap: 0", 600)));
    for page in 0..10u64 {
        let first = 60 * page as usize + 1;
        assert_on(&layout, &format!("i{first}"), page, 0.0, 0.0);
        assert_on(&layout, &format!("i{}", first + 59), page, 200.0, 580.0);
    }
    assert_eq!(layout.get("i600").page, 9);
    // nothing is on an eleventh page
    assert!(layout.items.iter().all(|item| item.page <= 9));
}

#[test]
fn a_forced_break_to_a_side_in_a_container_leaves_a_page_empty_if_it_has_to() {
    // The first page is a right page and the second a left one: a break to the right page
    // continues the container on the third page, and a break to the left page on the second.
    let right = layout(
        "break_right",
        &doc("#i3 { break-before: right }", &container("column-count: 2; column-gap: 0", 4)),
    );
    assert_eq!(right.get("i2").page, 0);
    assert_on(&right, "i3", 2, 0.0, 0.0);
    let left = layout(
        "break_left",
        &doc("#i3 { break-before: left }", &container("column-count: 2; column-gap: 0", 4)),
    );
    assert_on(&left, "i3", 1, 0.0, 0.0);
    assert_on(&left, "i4", 1, 200.0, 0.0);
}

#[test]
fn a_container_in_a_document_that_is_cropped_is_one_box() {
    // the document is one page as high as the content, and the columns of a container are
    // balanced as always
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join("multicol__crop.html");
    let output = dir.join("multicol__crop.pdf");
    let dump = dir.join("multicol__crop.json");
    std::fs::write(
        &input,
        "<!DOCTYPE html><style>body { margin: 0; width: 400px } .i { height: 20px }</style>\
         <div id=m style=\"column-count: 2; column-gap: 0\"><div class=i id=i1></div><div class=i id=i2></div>\
         <div class=i id=i3></div><div class=i id=i4></div></div>",
    )
    .unwrap();
    let out = common::umbruch()
        .unwrap()
        .args(["--no-system-fonts", "--crop", "--dump-layout"])
        .arg(&dump)
        .arg(&input)
        .arg(&output)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let value: Value = serde_json::from_str(&std::fs::read_to_string(dump).unwrap()).unwrap();
    fn find<'a>(node: &'a Value, id: &str) -> Option<&'a Value> {
        if node["id"] == id {
            return Some(node);
        }
        node["children"].as_array()?.iter().find_map(|child| find(child, id))
    }
    let get = |id: &str| find(&value["document"], id).unwrap_or_else(|| panic!("no box {id}"));
    assert_eq!(get("m")["border_box"]["height"].as_f64().unwrap(), 40.0);
    assert_eq!(get("i2")["border_box"]["x"].as_f64().unwrap(), 0.0);
    assert_eq!(get("i3")["border_box"]["x"].as_f64().unwrap(), 200.0);
    assert_eq!(get("i4")["page"].as_u64().unwrap(), 0);
}

#[test]
fn the_parts_of_split_boxes_are_painted_in_the_same_order_every_time() {
    // several boxes with a background that are cut between columns and pages: the parts of them
    // were made in the order of a hash map, which is not the same in every run of the program
    let boxes: String = (0..6)
        .map(|number| {
            format!("<div style=\"background: rgb(10, {}, 30)\">{}</div>", 20 + number, items(number * 25 + 1, 25))
        })
        .collect();
    let body = format!("<div id=m style=\"column-count: 2; column-gap: 0\">{boxes}</div>");
    let html = doc("", &body);
    let first = format!("{:?}", layout("order_0", &html).rects);
    for run in 1..8 {
        assert_eq!(format!("{:?}", layout(&format!("order_{run}"), &html).rects), first, "run {run}");
    }
}

#[test]
fn a_container_with_a_spanner_is_split_over_pages() {
    // 70 items in front of the spanner: 60 fill the first page, and the 10 that are left are
    // balanced in front of it on the second
    let layout = layout(
        "spanner_pages",
        &doc(
            "",
            &format!(
                "<div id=m style=\"column-count: 2; column-gap: 0\">{}\
                 <div id=s style=\"column-span: all; height: 40px\"></div>{}</div>\
                 <p id=after style=\"margin:0;height:20px\"></p>",
                items(1, 70),
                items(71, 4)
            ),
        ),
    );
    assert_on(&layout, "i30", 0, 0.0, 580.0);
    assert_on(&layout, "i31", 0, 200.0, 0.0);
    assert_on(&layout, "i60", 0, 200.0, 580.0);
    assert_on(&layout, "i61", 1, 0.0, 0.0);
    assert_on(&layout, "i65", 1, 0.0, 80.0);
    assert_on(&layout, "i66", 1, 200.0, 0.0);
    assert_at(&layout, "s", 0.0, 100.0, 400.0);
    assert_on(&layout, "s", 1, 0.0, 100.0);
    // the items behind the spanner are balanced, too
    assert_on(&layout, "i71", 1, 0.0, 140.0);
    assert_on(&layout, "i72", 1, 0.0, 160.0);
    assert_on(&layout, "i73", 1, 200.0, 140.0);
    assert_on(&layout, "after", 1, 0.0, 180.0);
}

#[test]
fn a_spanner_in_a_container_is_split_over_pages() {
    let layout = layout(
        "spanner_split",
        &doc(
            "",
            &format!(
                "<div id=m style=\"column-count: 2; column-gap: 0\">{}\
                 <div id=s style=\"column-span: all\"><div id=a1 style=\"height: 400px\"></div>\
                 <div id=a2 style=\"height: 400px\"></div></div>{}</div>",
                items(1, 4),
                items(5, 2)
            ),
        ),
    );
    assert_on(&layout, "i2", 0, 0.0, 20.0);
    assert_on(&layout, "i3", 0, 200.0, 0.0);
    assert_on(&layout, "a1", 0, 0.0, 40.0);
    assert_on(&layout, "a2", 1, 0.0, 0.0);
    assert_on(&layout, "i5", 1, 0.0, 400.0);
    assert_on(&layout, "i6", 1, 200.0, 400.0);
}

#[test]
fn a_container_with_spanners_keeps_its_border_and_its_margins_stay_in_it() {
    // the margin of a spanner that is the first kid does not collapse with the one of the
    // container, and the margins of two spanners collapse with each other
    let layout = layout(
        "spanner_edges",
        &doc(
            "",
            "<div id=m style=\"column-count: 2; column-gap: 0; margin-top: 10px; border-top: 5px solid\">\
             <div id=s1 style=\"column-span: all; height: 20px; margin: 30px 0\"></div>\
             <div id=s2 style=\"column-span: all; height: 20px; margin: 20px 0\"></div>\
             <div id=i1 style=\"height:20px\"></div></div>",
        ),
    );
    assert_at(&layout, "m", 0.0, 10.0, 400.0);
    assert_at(&layout, "s1", 0.0, 45.0, 400.0);
    assert_at(&layout, "s2", 0.0, 95.0, 400.0);
    // behind the second spanner: its bottom margin, and the item keeps its place in its column
    assert_at(&layout, "i1", 0.0, 135.0, 200.0);
}

#[test]
fn a_box_with_a_spanner_in_a_container_is_split_over_pages() {
    // as `a_container_with_a_spanner_is_split_over_pages`, with the content in a box that the
    // spanner cuts
    let layout = layout(
        "nested_spanner_pages",
        &doc(
            "",
            &format!(
                "<div id=m style=\"column-count: 2; column-gap: 0\"><section id=a>{}\
                 <div id=s style=\"column-span: all; height: 40px\"></div>{}</section></div>\
                 <p id=after style=\"margin:0;height:20px\"></p>",
                items(1, 70),
                items(71, 4)
            ),
        ),
    );
    assert_on(&layout, "i60", 0, 200.0, 580.0);
    assert_on(&layout, "i61", 1, 0.0, 0.0);
    assert_on(&layout, "i66", 1, 200.0, 0.0);
    assert_on(&layout, "s", 1, 0.0, 100.0);
    assert_on(&layout, "i71", 1, 0.0, 140.0);
    assert_on(&layout, "i73", 1, 200.0, 140.0);
    assert_on(&layout, "after", 1, 0.0, 180.0);
}

#[test]
fn a_box_that_a_spanner_cuts_has_its_top_in_front_of_it_and_its_bottom_behind_it() {
    let layout = layout(
        "nested_spanner_edges",
        &doc(
            "",
            &format!(
                "<div id=m style=\"column-count: 2; column-gap: 0\">\
                 <section id=a style=\"border-top: 5px solid; border-bottom: 5px solid; margin: 10px 0\">{}\
                 <div id=b><div id=s style=\"column-span: all; height: 40px\"></div></div>{}</section></div>\
                 <p id=after style=\"margin:0;height:20px\"></p>",
                items(1, 2),
                items(3, 2)
            ),
        ),
    );
    // the first part of the section has its top margin and border, and is cut in front of the
    // spanner (the box around the spanner, too: its part in front of it is empty)
    assert_at(&layout, "a", 0.0, 10.0, 200.0);
    assert_at(&layout, "i1", 0.0, 15.0, 200.0);
    // (the section is cut between the columns, too: the second one goes on with it)
    assert_at(&layout, "i2", 200.0, 0.0, 200.0);
    assert_at(&layout, "s", 0.0, 35.0, 400.0);
    // the last part has the bottom border (and the bottom margin, which is at the end of the
    // content of the last row, which a column does not keep)
    assert_at(&layout, "i3", 0.0, 75.0, 200.0);
    assert_at(&layout, "i4", 200.0, 75.0, 200.0);
    assert_at(&layout, "after", 0.0, 100.0, 400.0);
}

#[test]
fn a_spanner_that_cannot_be_taken_out_of_a_container_that_is_split_over_pages_is_in_a_column() {
    // a box with a `min-height` is not cut around the spanner in it, and the container is split
    // over pages all the same: the spanner is in a column, and no content is lost
    let layout = layout(
        "nested_spanner_stopgap",
        &doc(
            "",
            &format!(
                "<div id=m style=\"column-count: 2; column-gap: 0\"><section style=\"min-height: 10px\">{}\
                 <div id=s style=\"column-span: all; height: 40px\"></div>{}</section></div>",
                items(1, 70),
                items(71, 70)
            ),
        ),
    );
    assert!(layout.log.contains("laid out in its columns"), "{}", layout.log);
    assert_on(&layout, "i61", 1, 0.0, 0.0);
    let [_, _, width, _] = layout.get("s").rect;
    assert_close(width, 200.0, "width of s");
    assert_eq!(layout.get("i140").page, 2);
}
