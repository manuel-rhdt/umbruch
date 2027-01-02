//! `float: left` and `float: right` beside the text: Taffy places the float and the first lines
//! of the paragraph after it go around it (as long as the float is, whatever the text is). The
//! text is expressed against the layout dump: the lines of a paragraph are the `newline`s of a
//! run of text, which move the pen by `x_offset`.

use crate::common;

use serde_json::{Value, json};

fn dump(name: &str, body: &str) -> Value {
    let html = format!(
        r#"<!DOCTYPE html><html><head><style>
        @page {{ size: 300px 400px; margin: 0 }}
        body, p, h2, div {{ margin: 0; padding: 0 }}
        body {{ font: 16px/20px sans-serif }}
        </style></head><body>{}</body></html>"#,
        body
    );
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("float_sides__{}.html", name));
    std::fs::write(&input, html).unwrap();
    let output = common::umbruch()
        .unwrap()
        .arg("--dump-layout")
        .arg("-")
        .arg(&input)
        .arg(dir.join(format!("float_sides__{}.pdf", name)))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    serde_json::from_slice(&output.stdout).unwrap()
}

/// `(page, x, y, width, height)` of the pieces of the background of a colour.
fn rects(dump: &Value, color: [u8; 3]) -> Vec<(u64, f64, f64, f64, f64)> {
    let color = json!([color[0], color[1], color[2], 255]);
    dump["paint"]["rects"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|rect| rect["color"] == color)
        .map(|rect| {
            (
                rect["page"].as_u64().unwrap(),
                rect["x"].as_f64().unwrap(),
                rect["y"].as_f64().unwrap(),
                rect["width"].as_f64().unwrap(),
                rect["height"].as_f64().unwrap(),
            )
        })
        .collect()
}

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const YELLOW: [u8; 3] = [255, 255, 0];

/// Words that are as long as a line of 100px (a few of them go on a line of 200px).
const WORDS: &str = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho \
     sigma tau upsilon phi chi psi omega alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi";

/// The x positions of the lines of the text of the first paragraph (the first run of text).
fn line_starts(dump: &Value) -> Vec<f64> {
    let run = &dump["paint"]["text"][0];
    let mut x = run["x"].as_f64().unwrap();
    let mut starts = vec![x];
    for op in run["ops"].as_array().unwrap() {
        if op["op"] == "newline" {
            x += op["x_offset"].as_f64().unwrap();
            starts.push(x);
        }
    }
    starts
}

fn float(side: &str, height: u32) -> String {
    format!(r#"<div style="float: {side}; width: 100px; height: {height}px; background-color: #f00"></div>"#)
}

#[test]
fn the_first_lines_go_around_a_float_at_the_left() {
    // (a float of 50px takes the lines that start above 50px: three lines of 20px)
    let body = format!(r#"{}<p style="background-color: #0f0">{WORDS}</p>"#, float("left", 50));
    let dump = dump("left", &body);
    assert_eq!(rects(&dump, RED), [(0, 0.0, 0.0, 100.0, 50.0)]);
    // (the box of the paragraph is as wide as the page: only its lines are shorter)
    assert_eq!(rects(&dump, GREEN)[0].3, 300.0);
    let starts = line_starts(&dump);
    assert_eq!(starts[..5], [100.0, 100.0, 100.0, 0.0, 0.0]);
}

#[test]
fn the_lines_beside_a_float_at_the_right_are_shorter() {
    let alone = dump("alone", &format!(r#"<p style="background-color: #0f0">{WORDS}</p>"#));
    let body = format!(r#"{}<p style="background-color: #0f0">{WORDS}</p>"#, float("right", 50));
    let dump = dump("right", &body);
    assert_eq!(rects(&dump, RED), [(0, 200.0, 0.0, 100.0, 50.0)]);
    // (they start at the left edge, and the text needs more of them)
    assert!(line_starts(&dump).iter().all(|&x| x == 0.0));
    assert!(rects(&dump, GREEN)[0].4 > rects(&alone, GREEN)[0].4);
}

#[test]
fn a_paragraph_is_as_high_as_its_lines_and_the_next_one_goes_around_the_float_too() {
    // (CSS 2: a float does not stretch the paragraph beside it; what follows is beside it as well)
    let body = format!(r#"{}<p style="background-color: #0f0">short</p><p style="background-color: #ff0">{WORDS}</p>"#, float("left", 60));
    let dump = dump("short", &body);
    assert_eq!(rects(&dump, GREEN), [(0, 0.0, 0.0, 300.0, 20.0)]);
    // (the second paragraph starts below the first, and its lines up to the bottom of the float
    // are beside the float: two lines of 20px, of 60px)
    assert_eq!(rects(&dump, YELLOW)[0].2, 20.0);
    let run = &dump["paint"]["text"][1];
    assert_eq!(run["x"].as_f64().unwrap(), 100.0);
    let starts: Vec<f64> = {
        let mut x = run["x"].as_f64().unwrap();
        let mut starts = vec![x];
        for op in run["ops"].as_array().unwrap() {
            if op["op"] == "newline" {
                x += op["x_offset"].as_f64().unwrap();
                starts.push(x);
            }
        }
        starts
    };
    assert_eq!(starts[..4], [100.0, 100.0, 0.0, 0.0]);
}

#[test]
fn a_paragraph_in_a_block_goes_around_a_float_in_front_of_the_block() {
    let body = format!(r#"{}<div><p style="background-color: #0f0">{WORDS}</p></div>"#, float("left", 50));
    let dump = dump("nested", &body);
    let starts = line_starts(&dump);
    assert_eq!(starts[..4], [100.0, 100.0, 100.0, 0.0]);
}

#[test]
fn clear_moves_a_block_below_the_floats() {
    let body = format!(
        r#"{}<p style="background-color: #0f0">short</p><p style="clear: left; background-color: #ff0">cleared</p>"#,
        float("left", 60)
    );
    let dump = dump("clear", &body);
    assert_eq!(rects(&dump, GREEN), [(0, 0.0, 0.0, 300.0, 20.0)]);
    assert_eq!(rects(&dump, YELLOW)[0].2, 60.0);
    // (a float at the other side is not cleared)
    let body = format!(
        r#"{}<p style="background-color: #0f0">short</p><p style="clear: right; background-color: #ff0">not cleared</p>"#,
        float("left", 60)
    );
    assert_eq!(rects(&self::dump("clear_other", &body), YELLOW)[0].2, 20.0);
}

#[test]
fn floats_at_both_sides_take_the_lines_between_them() {
    let body = format!(r#"{}{}<p style="background-color: #0f0">{WORDS}</p>"#, float("left", 30), float("right", 50));
    let dump = dump("both", &body);
    // (two lines have a float at each side, one has a float at the right only)
    let starts = line_starts(&dump);
    assert_eq!(starts[..4], [100.0, 100.0, 0.0, 0.0]);
}

#[test]
fn a_floated_inline_element_is_a_float_beside_the_text() {
    // (`float` makes the `span` block-level; it is at the start of the paragraph it is in)
    let body = format!(
        r#"<p style="background-color: #0f0"><span style="float: left; width: 100px; height: 50px; background-color: #f00"></span>{WORDS}</p>"#
    );
    let dump = dump("inline_float", &body);
    assert_eq!(rects(&dump, RED), [(0, 0.0, 0.0, 100.0, 50.0)]);
    let starts = line_starts(&dump);
    assert_eq!(starts[..4], [100.0, 100.0, 100.0, 0.0]);
}

#[test]
fn a_float_in_the_middle_of_a_paragraph_does_not_split_it() {
    // (the float is placed at the top of the paragraph: the text before and after it are one
    // paragraph, whose first lines go around the float)
    let body = format!(
        r#"<p style="background-color: #0f0">alpha <span style="float: right; width: 100px; height: 50px; background-color: #f00"></span>{WORDS}</p>"#
    );
    let dump = dump("inline_float_middle", &body);
    assert_eq!(rects(&dump, RED), [(0, 200.0, 0.0, 100.0, 50.0)]);
    assert_eq!(rects(&dump, GREEN).len(), 1);
}

#[test]
fn clear_of_a_br_moves_what_is_behind_it_below_the_floats() {
    let float = float("left", 60);
    let after = r#"<div style="background-color: #ff0">after</div>"#;
    for (name, br, y) in [
        ("css", r#"<br style="clear: both">"#, 60.0),
        ("all", r#"<br clear="all">"#, 60.0),
        ("upper_case", r#"<br clear="LEFT">"#, 60.0),
        ("other_side", r#"<br clear="right">"#, 20.0),
        ("none", "<br>", 20.0),
    ] {
        // the `<br>` alone, behind text, at the end of a block and in an inline box
        for (place, body) in [
            ("alone", format!("{float}{br}{after}")),
            ("text", format!("{float}text{br}{after}")),
            ("end", format!("{float}<p>text{br}</p>{after}")),
            ("span", format!("{float}<span>text{br}</span>{after}")),
        ] {
            let dump = dump(&format!("clear_br_{name}_{place}"), &body);
            assert_eq!(rects(&dump, YELLOW)[0].2, y, "{name}, {place}");
        }
    }
    // the text behind it is in the same paragraph, which has the lines at the top and at 60px
    let body = format!(r#"{float}<p style="background-color: #ff0">one<br clear="all">two</p>"#);
    assert_eq!(rects(&dump("clear_br_paragraph", &body), YELLOW), [(0, 0.0, 0.0, 300.0, 80.0)]);
}

#[test]
fn a_floated_inline_element_behind_a_br_is_on_the_next_line() {
    let float = |color: &str| {
        format!(r#"<span style="float: left; width: 50px; height: 50px; background-color: {color}"></span>"#)
    };
    let (red, green) = (float("#f00"), float("#0f0"));
    for (name, br, at) in [("plain", "<br>", (50.0, 20.0)), ("clear", r#"<br clear="all">"#, (0.0, 50.0))] {
        let dump = dump(&format!("float_behind_br_{name}"), &format!("{red}\n{br}\n{green}\n"));
        assert_eq!(rects(&dump, RED), [(0, 0.0, 0.0, 50.0, 50.0)], "{name}");
        assert_eq!(rects(&dump, GREEN), [(0, at.0, at.1, 50.0, 50.0)], "{name}");
    }
}

/// Floats far below a paragraph do not make its line breaking cost more: a document with many
/// pages of paragraphs and floats between them is laid out in a moment.
#[test]
fn floats_far_below_a_paragraph_do_not_slow_it_down() {
    let text = "Lorem ipsum dolor sit amet, consectetur adipiscing elit. ".repeat(40);
    let mut body = String::new();
    for i in 0..60 {
        body.push_str(&format!("<p>{text}</p>"));
        if i % 6 == 0 {
            body.push_str("<div style='float: left; clear: left; width: 80px; height: 60px; background: #00f'></div>");
        }
    }
    let start = std::time::Instant::now();
    let dump = dump("far_below", &body);
    assert!(start.elapsed().as_secs() < 10, "took {:?}", start.elapsed());
    assert!(dump["paint"]["rects"].as_array().unwrap().len() > 0);
}

/// A float that is on another page does not shape the lines of the page after it, although the
/// layout of the whole document has the paragraph beside the float.
#[test]
fn a_float_on_the_page_before_does_not_shorten_the_lines_of_the_next() {
    let body = format!(r#"{}<p style="break-before: page">{WORDS}</p>"#, float("left", 50));
    let dump = dump("other_page", &body);
    assert_eq!(rects(&dump, RED), [(0, 0.0, 0.0, 100.0, 50.0)]);
    let run = &dump["paint"]["text"][0];
    assert_eq!(run["page"], 1);
    assert!(line_starts(&dump).iter().all(|&x| x == 0.0), "{:?}", line_starts(&dump));
}

/// The boxes `[x, y, width, height]` of the lines of the text on every page. The pages have to be as high
/// as the paginator has counted them.
fn lines_on_pages(name: &str, body: &str) -> Vec<Vec<[f64; 4]>> {
    let html = format!(
        r#"<!DOCTYPE html><html><head><style>
        @page {{ size: 300px 400px; margin: 0 }}
        body, p, div {{ margin: 0; padding: 0 }}
        body {{ font: 16px/20px sans-serif }}
        </style></head><body>{body}</body></html>"#
    );
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("float_pages__{name}.html"));
    std::fs::write(&input, html).unwrap();
    let output = common::umbruch()
        .unwrap()
        .args(["--no-system-fonts", "--dump-pagination", "-"])
        .arg(&input)
        .arg(dir.join(format!("float_pages__{name}.pdf")))
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{log}");
    assert!(!log.contains("the paginator counted"), "{name}: {log}");
    let dump: Value = serde_json::from_slice(&output.stdout).unwrap();
    let pages: Vec<Vec<[f64; 4]>> = dump["pages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|page| {
            let paragraphs = page["paragraphs"].as_array().unwrap().iter();
            let boxes = paragraphs.flat_map(|paragraph| paragraph["boxes"].as_array().unwrap());
            boxes.map(|line| std::array::from_fn(|index| line[index].as_f64().unwrap())).collect()
        })
        .collect();
    for line in pages.iter().flatten() {
        assert!(line[1] + line[3] <= 400.5, "{name}: a line is below the page: {line:?}");
        assert!(line[0] >= -0.5 && line[0] + line[2] <= 300.5, "{name}: a line is beside the page: {line:?}");
    }
    pages
}

/// The lines whose top is between `from` and `to`.
fn between(lines: &[[f64; 4]], from: f64, to: f64) -> Vec<[f64; 4]> {
    lines.iter().copied().filter(|line| line[1] >= from && line[1] < to).collect()
}

/// The lines of a paragraph are as many as the floats of its own page leave room for, whatever the
/// paragraphs in front of it have done to the floats in a layout without pages.
#[test]
fn the_floats_of_a_page_are_where_its_text_has_come_to() {
    for height in (0..400).step_by(20) {
        let body = format!(
            "<div style='height:{height}px'></div>\
             <div style='float:left;clear:left;width:100px;height:120px'></div><p>alpha</p>\
             <div style='float:left;clear:left;width:100px;height:120px'></div><p>{WORDS}</p>\
             <div style='float:right;width:180px;height:70px'></div><p>{WORDS}</p><p>{WORDS}</p>"
        );
        let pages = lines_on_pages(&format!("sweep_{height}"), &body);
        assert!(pages.len() > 1);
    }
}

/// A float that the page starts with is at its top, and its clearance is only from the floats of the page.
#[test]
fn a_float_is_not_below_the_floats_of_the_page_before() {
    let pages = lines_on_pages(
        "clear",
        &format!(
            "<div style='height:300px'></div><div style='float:left;width:60px;height:90px'></div>\
             <div style='float:left;clear:left;width:100px;height:100px'></div><p>{WORDS}</p>"
        ),
    );
    let beside = between(&pages[1], 0.0, 400.0);
    // (the paragraph starts on the first page, beside the first float)
    assert!(between(&pages[0], 300.0, 400.0).iter().all(|line| line[0] == 60.0), "{:?}", pages[0]);
    assert!(!beside.is_empty());
}

/// A box that starts a formatting context is as wide as the floats of its page let it be, and so are the
/// columns in it.
#[test]
fn a_box_beside_a_float_has_its_width_and_the_columns_in_it_too() {
    let text = "alpha beta gamma ".repeat(12);
    let float = "<div style='float:left;width:180px;height:120px'></div>";
    let pages = lines_on_pages("box", &format!("{float}<div style='overflow:hidden'><p>{text}</p></div>"));
    assert!(pages[0].iter().all(|line| line[0] == 180.0), "{:?}", pages[0]);
    let pages = lines_on_pages(
        "columns",
        &format!("{float}<div style='overflow:hidden'><div style='columns:2;column-gap:10px'><p>{text}</p></div></div>"),
    );
    assert!(pages[0].iter().all(|line| line[0] == 180.0 || line[0] == 245.0), "{:?}", pages[0]);
}

/// A table with a row that is split over pages is beside a float if there is room for it, like any other table. On the
/// next page, where the float is not, it is as wide as the page, and the row goes on with the next word.
/// (Chromium does the same.)
#[test]
fn a_table_with_a_row_that_is_split_is_beside_the_float() {
    let text = "alpha beta ".repeat(70);
    let pages = lines_on_pages(
        "table",
        &format!(
            "<div style='float:left;width:180px;height:120px'></div>\
             <table style='border-spacing:0'><tr><td style='padding:0'><p>{text}</p></table>"
        ),
    );
    assert!(pages.len() > 1);
    assert!(pages[0][0][0] >= 180.0 && pages[0][0][1] == 0.0, "{:?}", pages[0][0]);
    assert!(pages[0].iter().all(|line| line[2] <= 120.0), "{pages:?}");
    assert_eq!(pages[1][0][..2], [0.0, 0.0]);
    assert!(pages[1][0][2] > 180.0, "{:?}", pages[1][0]);
    // (140 words that are 35px to 45px wide)
    let words: f64 = pages.iter().flatten().map(|line| line[2]).sum::<f64>() / 40.0;
    assert!((125.0..160.0).contains(&words), "{words} words: {pages:?}");
}

/// The floats in columns are placed for the column that they are in.
#[test]
fn floats_in_columns_that_are_split_over_pages_are_counted_in_their_column() {
    let part = format!("<div style='float:left;clear:left;width:40px;height:70px'></div><p>{WORDS}</p>");
    let pages = lines_on_pages("in_columns", &format!("<div style='height:130px'></div><div style='columns:2;column-gap:10px'>{}</div>", part.repeat(4)));
    assert!(pages.len() > 1);
}

/// A float in a float moves the text of the float, and not the one beside it.
#[test]
fn floats_in_floats_are_in_the_context_of_the_float() {
    let inner = "<div style='float:left;width:40px;height:50px'></div>";
    let pages = lines_on_pages(
        "nested",
        &format!("<div style='height:260px'></div><div style='float:left;width:140px'>{inner}<p>alpha beta gamma delta epsilon</p></div><p>{WORDS}</p>"),
    );
    let first = between(&pages[0], 260.0, 280.0);
    assert!(first.iter().any(|line| line[0] == 40.0) && first.iter().any(|line| line[0] == 140.0), "{first:?}");
}

/// The sides of floats are physical: `left` is the left in text from right to left, too.
#[test]
fn a_float_at_the_left_of_right_to_left_text_is_at_the_left() {
    let dump = dump(
        "rtl",
        &format!("<div dir=rtl><div style='float:left;width:100px;height:60px;background:#f00'></div><p>{WORDS}</p></div>"),
    );
    assert_eq!(rects(&dump, RED), [(0, 0.0, 0.0, 100.0, 60.0)]);
    let pages = lines_on_pages(
        "rtl",
        &format!("<div dir=rtl><div style='float:left;width:100px;height:60px'></div><p>{WORDS}</p></div>"),
    );
    assert!(between(&pages[0], 0.0, 60.0).iter().all(|line| line[0] >= 99.5), "{:?}", pages[0]);
    assert!(between(&pages[0], 60.0, 400.0).iter().any(|line| line[0] < 99.0), "{:?}", pages[0]);
}

/// A float behind a paragraph does not take room beside its lines, also where a negative margin moves it
/// up to them.
#[test]
fn a_float_does_not_narrow_the_lines_in_front_of_it() {
    let words = "alpha beta gamma delta ".repeat(8);
    let without = lines_on_pages("behind_none", &format!("<p>{words}</p>"));
    let with = lines_on_pages(
        "behind",
        &format!("<p>{words}</p><div style='float:left;margin-top:-30px;width:100px;height:60px'></div>"),
    );
    assert_eq!(without, with);
}

/// The margins of an empty box at the top of a page adjoin the break, and those of an empty box in front of
/// one that clears collapse with the ones of the page's first box (Chromium does the same).
#[test]
fn margins_collapse_through_empty_boxes_in_front_of_text_and_floats() {
    let tall = "<div style='height:210px;contain:size'></div>";
    let pages = lines_on_pages("empty_at_top", &format!("{tall}<p style='margin:16px 0'></p><div style='height:210px;contain:size'>x</div>"));
    assert_eq!(pages[1][0][1], 0.0);
    let pages = lines_on_pages(
        "empty_then_clear",
        "<div style='float:left;width:60px;height:30px'></div><div style='margin:12px 0'></div><div style='clear:left'>x</div>",
    );
    assert_eq!(pages[0][0][1], 42.0);
}

/// Text that has no room beside the floats goes below them, with the negative margin on the page.
#[test]
fn a_negative_margin_moves_the_floats_in_front_of_the_text_too() {
    let floats = "<div style='float:left;width:180px;height:210px'></div><div style='float:left;width:119px;height:210px'></div>";
    let pages = lines_on_pages("negative", &format!("{floats}<p style='margin:-6px 0 8px'>alpha</p>"));
    assert_eq!(pages[0][0][1], 204.0);
}

/// A page is not full because a float reaches its bottom: the text behind the float goes beside it, if it
/// has room there. This is page 82 of the Henry Mountains book, which had a figure alone at its end. The
/// cost of a page counts the empty room beside its floats like the one below them.
#[test]
fn text_is_not_moved_away_from_the_room_beside_a_float() {
    let float = "<div style='height:200px'></div><div style='float:right;width:100px;height:200px'></div>";
    // All the ways to break the 11 lines cost the same: 10 of them have room beside the float.
    let lines = "<p>alpha</p>".repeat(11);
    let tie = lines_on_pages("room_beside_tie", &format!("{float}{lines}"));
    // The second page is fuller with the lines, so it costs less to move them there.
    let boxes = "<div style='height:340px'></div><div style='height:100px'></div>";
    let lines = "<p>alpha</p>".repeat(3);
    let fuller = lines_on_pages("room_beside_fuller", &format!("{float}{lines}{boxes}"));
    assert_eq!((tie[0].len(), fuller[0].len()), (10, 3));
}
