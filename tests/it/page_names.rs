//! Named pages (`page`, `@page name`) and the margins of left and right pages.

use crate::common;

use serde_json::Value;

/// 300pt pages, so a page is 400px wide; the margins are 40pt, which is 53.33px.
const PAGE: &str = "@page { size: 300pt 300pt; margin: 50pt 40pt; \
    @top-center { content: \"HEAD\" } @bottom-center { content: counter(page) } }";

fn dump(name: &str, html: &str) -> Value {
    let dir = crate::common::tmp_dir(module_path!());
    std::fs::create_dir_all(dir).unwrap();
    let input = dir.join(format!("page_names_{}.html", name));
    std::fs::write(&input, html).unwrap();
    let output = common::umbruch()
        .unwrap()
        .arg("--dump-layout")
        .arg("-")
        .arg(&input)
        .arg(dir.join(format!("page_names_{}.pdf", name)))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

/// The text of the page, as `(is_margin_box, x, number of glyphs)` for every run.
fn runs(dump: &Value, page: u64) -> Vec<(bool, f64, usize)> {
    dump["paint"]["text"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|run| run["page"] == page)
        .map(|run| {
            let ops = run["ops"].as_array().unwrap();
            let glyphs = ops
                .iter()
                .filter(|op| op["op"] == "kerned")
                .map(|op| {
                    op["items"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|item| item.is_array())
                        .map(|item| item.as_array().unwrap().len())
                        .sum::<usize>()
                })
                .sum();
            (ops[0]["op"] == "artifact", run["x"].as_f64().unwrap(), glyphs)
        })
        .collect()
}

fn page_count(dump: &Value) -> u64 {
    dump["paint"]["text"]
        .as_array()
        .unwrap()
        .iter()
        .map(|run| run["page"].as_u64().unwrap() + 1)
        .max()
        .unwrap()
}

/// Whether the page has the header (the four letters of "HEAD").
fn has_header(dump: &Value, page: u64) -> bool {
    runs(dump, page)
        .iter()
        .any(|&(margin_box, _, glyphs)| margin_box && glyphs == 4)
}

fn close(actual: f64, expected: f64) -> bool {
    (actual - expected).abs() < 0.5
}

const STYLE: &str = "body { margin: 0 } p { margin: 0 }";

#[test]
fn a_change_of_the_page_name_breaks_the_page() {
    let dump = dump(
        "break",
        &format!(
            "<style>{PAGE} {STYLE} .c {{ page: chapter }}</style>\
             <p>a</p><p>b</p><div class=c><p>c</p></div><p>d</p>"
        ),
    );
    // a and b share a page, c is on a page of its own, and so is d
    assert_eq!(page_count(&dump), 3);
}

#[test]
fn the_same_page_name_does_not_break_the_page() {
    let dump = dump(
        "same",
        &format!(
            "<style>{PAGE} {STYLE} p {{ page: chapter }}</style><p>a</p><p>b</p><p>c</p>"
        ),
    );
    assert_eq!(page_count(&dump), 1);
}

#[test]
fn page_names_are_inherited_by_children() {
    let dump = dump(
        "inherit",
        &format!(
            "<style>{PAGE} {STYLE} .c {{ page: chapter }}</style>\
             <div class=c><p>a</p><div><p>b</p></div></div>"
        ),
    );
    assert_eq!(page_count(&dump), 1);
}

#[test]
fn auto_is_the_name_of_the_parent() {
    // `auto` does not reset the name: the paragraphs stay on one page
    let dump = dump(
        "auto",
        &format!(
            "<style>{PAGE} {STYLE} .c {{ page: chapter }} .d {{ page: auto }}</style>\
             <div class=c><p>a</p><div class=d><p>b</p></div></div>"
        ),
    );
    assert_eq!(page_count(&dump), 1);
}

#[test]
fn a_child_can_have_another_name() {
    let dump = dump(
        "other",
        &format!(
            "<style>{PAGE} {STYLE} .c {{ page: chapter }} .d {{ page: appendix }}</style>\
             <div class=c><p>a</p><div class=d><p>b</p></div></div>"
        ),
    );
    assert_eq!(page_count(&dump), 2);
}

#[test]
fn rules_for_a_page_name_apply_to_those_pages_only() {
    let dump = dump(
        "rules",
        &format!(
            "<style>{PAGE} {STYLE} @page chapter {{ @top-center {{ content: none }} }} \
             .c {{ page: chapter }}</style><p>a</p><div class=c><p>b</p></div><p>c</p>"
        ),
    );
    assert!(has_header(&dump, 0));
    assert!(!has_header(&dump, 1));
    assert!(has_header(&dump, 2));
}

#[test]
fn named_first_is_the_first_page_of_the_document() {
    // CSS Paged Media 3, 4.2.2: `:first` is the first printed page of the document, and the name
    // only adds the condition that the page has it. Two chapters of two pages each: only the first
    // page of the first chapter has no header, not the first page of the second one.
    let dump = dump(
        "first_named",
        &format!(
            "<style>{PAGE} {STYLE} @page chapter:first {{ @top-center {{ content: none }} }} \
             section {{ page: chapter; break-before: page }} p {{ break-after: page }}</style>\
             <section><p>a</p><p>b</p></section><section><p>c</p><p>d</p></section>"
        ),
    );
    assert_eq!(page_count(&dump), 4);
    assert!(!has_header(&dump, 0));
    assert!(has_header(&dump, 1));
    assert!(has_header(&dump, 2));
    assert!(has_header(&dump, 3));
}

#[test]
fn named_first_needs_the_name_on_the_first_page() {
    // the first page of the document is not a `chapter` page, so `chapter:first` matches no page
    let dump = dump(
        "first_unnamed",
        &format!(
            "<style>{PAGE} {STYLE} @page chapter:first {{ @top-center {{ content: none }} }} \
             section {{ page: chapter; break-before: page }}</style>\
             <div>cover</div><section><p>a</p></section>"
        ),
    );
    assert_eq!(page_count(&dump), 2);
    assert!(has_header(&dump, 0));
    assert!(has_header(&dump, 1));
}

/// Two chapters of two pages each, and the rest of the style sheet.
fn chapters(name: &str, rules: &str) -> Value {
    dump(
        name,
        &format!(
            "<style>{PAGE} {STYLE} {rules} \
             section {{ page: chapter; break-before: page }} p {{ break-after: page }}</style>\
             <section><p>a</p><p>b</p></section><section><p>c</p><p>d</p></section>"
        ),
    )
}

#[test]
fn nth_of_a_name_selects_pages_of_every_page_group() {
    // CSS GCPM 3, 3.2: every chapter (an element with a `page` name and a forced break) is a
    // page group, and `:nth(1 of chapter)` is the first page of each of them
    let dump = chapters("nth_first", "@page :nth(1 of chapter) { @top-center { content: none } }");
    assert_eq!(page_count(&dump), 4);
    let headers: Vec<bool> = (0..4).map(|page| has_header(&dump, page)).collect();
    assert_eq!(headers, [false, true, false, true]);
    let dump = chapters("nth_second", "@page :nth(2 of chapter) { @top-center { content: none } }");
    let headers: Vec<bool> = (0..4).map(|page| has_header(&dump, page)).collect();
    assert_eq!(headers, [true, false, true, false]);
}

#[test]
fn nth_of_a_name_takes_a_formula() {
    let dump = chapters("nth_formula", "@page :nth(n+2 of chapter) { @top-center { content: none } }");
    let headers: Vec<bool> = (0..4).map(|page| has_header(&dump, page)).collect();
    assert_eq!(headers, [true, false, true, false]);
}

#[test]
fn a_page_name_without_a_forced_break_makes_no_page_group() {
    // the chapters have the same name, so there is no break between them, and no group
    let dump = dump(
        "no_group",
        &format!(
            "<style>{PAGE} {STYLE} @page :nth(1 of chapter) {{ @top-center {{ content: none }} }} \
             section {{ page: chapter }} p {{ break-after: page }}</style>\
             <section><p>a</p><p>b</p></section><section><p>c</p><p>d</p></section>"
        ),
    );
    assert_eq!(page_count(&dump), 4);
    assert!((0..4).all(|page| has_header(&dump, page)));
}

#[test]
fn nth_without_a_name_counts_the_pages_of_the_document() {
    let dump = chapters("nth_document", "@page :nth(3) { @top-center { content: none } }");
    let headers: Vec<bool> = (0..4).map(|page| has_header(&dump, page)).collect();
    assert_eq!(headers, [true, true, false, true]);
    let dump = chapters("nth_even", "@page :nth(2n) { @top-center { content: none } }");
    let headers: Vec<bool> = (0..4).map(|page| has_header(&dump, page)).collect();
    assert_eq!(headers, [true, false, true, false]);
}

#[test]
fn a_page_is_part_of_the_groups_around_it() {
    // the book is a group of four pages, and each chapter in it a group of two: page 3 is the
    // third page of the book and the first of the second chapter
    let html = |rules: &str| {
        format!(
            "<style>{PAGE} {STYLE} {rules} \
             .book {{ page: book; break-before: page }} .chapter {{ page: chapter; break-before: page }} \
             p {{ break-after: page }}</style>\
             <div class=book><section class=chapter><p>a</p><p>b</p></section>\
             <section class=chapter><p>c</p><p>d</p></section></div>"
        )
    };
    let dump_of = |name: &str, rules: &str| dump(name, &html(rules));
    let dump = dump_of("book_third", "@page :nth(3 of book) { @top-center { content: none } }");
    assert_eq!(page_count(&dump), 4);
    assert_eq!((0..4).map(|page| has_header(&dump, page)).collect::<Vec<_>>(), [true, true, false, true]);
    let dump = dump_of("book_first", "@page :nth(1 of chapter) { @top-center { content: none } }");
    assert_eq!((0..4).map(|page| has_header(&dump, page)).collect::<Vec<_>>(), [false, true, false, true]);
}

#[test]
fn a_page_counter_can_restart_in_every_page_group() {
    // `counter-reset: page 0` on the first page of a chapter: its pages are 1 and 2 in each
    let dump = dump(
        "counter",
        &format!(
            "<style>{PAGE} {STYLE} @page :nth(1 of chapter) {{ counter-reset: page 0 }} \
             @page {{ @top-center {{ content: none }} @bottom-center {{ content: counter(page) }} }} \
             section {{ page: chapter; break-before: page }} p {{ break-after: page }}</style>\
             <section><p>a</p><p>b</p></section><section><p>c</p><p>d</p></section>"
        ),
    );
    // the footers: one digit each, and (with no header) the four pages have the same runs
    assert_eq!(page_count(&dump), 4);
    let footer = |page| {
        let text: Vec<String> = dump["paint"]["text"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|run| run["page"] == page)
            .flat_map(|run| run["pieces"].as_array().into_iter().flatten())
            .filter_map(|piece| piece["text"].as_str().map(str::to_owned))
            .collect();
        text.join("")
    };
    let footers: Vec<String> = (0..4).map(footer).collect();
    assert!(footers[0].ends_with('1') && footers[1].ends_with('2'), "{footers:?}");
    assert!(footers[2].ends_with('1') && footers[3].ends_with('2'), "{footers:?}");
}

#[test]
fn page_rules_are_applied_by_specificity() {
    // the more specific rule wins although it comes first
    let dump = dump(
        "specificity",
        &format!(
            "<style>{PAGE} {STYLE} @page chapter {{ @top-center {{ content: none }} }} \
             @page {{ @top-center {{ content: \"HEAD\" }} }} \
             .c {{ page: chapter }}</style><div class=c><p>b</p></div>"
        ),
    );
    assert!(!has_header(&dump, 0));
}

#[test]
fn left_and_right_pages_have_their_own_margins() {
    // The inner margin is 60pt (80px), the outer one 20pt (26.67px): the same total as the
    // default of 40pt on both sides.
    let dump = dump(
        "mirrored",
        &format!(
            "<style>{PAGE} {STYLE} \
             @page :right {{ margin-left: 20pt; margin-right: 60pt }} \
             @page :left {{ margin-left: 60pt; margin-right: 20pt }} \
             p {{ break-after: page }}</style><p>a</p><p>b</p><p>c</p>"
        ),
    );
    let body_x = |page| {
        runs(&dump, page)
            .iter()
            .find(|run| !run.0)
            .map(|run| run.1)
            .unwrap()
    };
    // the first page is a right page
    assert!(close(body_x(0), 80.0 / 3.0), "{}", body_x(0));
    assert!(close(body_x(1), 80.0), "{}", body_x(1));
    assert!(close(body_x(2), 80.0 / 3.0), "{}", body_x(2));
}

#[test]
fn margin_boxes_follow_the_margins_of_the_page() {
    let dump = dump(
        "margin_boxes",
        &format!(
            "<style>{PAGE} {STYLE} \
             @page :right {{ margin-left: 20pt; margin-right: 60pt }} \
             @page :left {{ margin-left: 60pt; margin-right: 20pt }} \
             @page {{ @top-left {{ content: \"HEAD\" }} @top-center {{ content: none }} @bottom-center {{ content: none }} }} \
             p {{ break-after: page }}</style><p>a</p><p>b</p>"
        ),
    );
    let header_x = |page| {
        runs(&dump, page)
            .iter()
            .find(|run| run.0)
            .map(|run| run.1)
            .unwrap()
    };
    // left-aligned in the content area of the page
    assert!(close(header_x(0), 80.0 / 3.0), "{}", header_x(0));
    assert!(close(header_x(1), 80.0), "{}", header_x(1));
}

#[test]
fn margin_boxes_apply_box_dimensions_and_vertical_alignment() {
    let position = |name, kind, style| {
        let dump = dump(
            name,
            &format!(
                "<style>@page {{ size: 300px 300px; margin: 60px 40px; \
                    @{kind} {{ content: 'Head'; font: 12px serif; {style} }} }} \
                    body {{ margin: 0 }}</style><p>Body</p>"
            ),
        );
        let head = dump["paint"]["text"].as_array().unwrap().iter()
            .find(|run| run["ops"][0]["op"] == "artifact").unwrap();
        (head["x"].as_f64().unwrap(), head["y"].as_f64().unwrap())
    };

    let (x, y) = position("box_top", "top-left", "vertical-align: top");
    let (inset_x, inset_y) = position(
        "box_inset", "top-left",
        "vertical-align: top; margin: 6px 0 0 4px; padding: 10% 0 0 12px",
    );
    assert!(close(inset_x - x, 16.0), "{inset_x} vs {x}");
    assert!(close(inset_y - y, 12.0), "{inset_y} vs {y}");

    let (_, middle) = position("box_middle", "top-left", "vertical-align: middle");
    let (_, padded) = position("box_bottom_padding", "top-left", "padding-bottom: 12px");
    assert!(close(middle - padded, 6.0), "{middle} vs {padded}");

    let (_, footer_top) = position("footer_top", "bottom-center", "height: 50%; vertical-align: top");
    let (_, footer_middle) = position("footer_middle", "bottom-center", "height: 50%; vertical-align: middle");
    let (_, footer_bottom) = position("footer_bottom", "bottom-center", "height: 50%; vertical-align: bottom");
    let (_, taller_bottom) = position("footer_taller", "bottom-center", "height: 40px; vertical-align: bottom");
    assert!(footer_top < footer_middle && footer_middle < footer_bottom);
    assert!(close(footer_middle - footer_top, footer_bottom - footer_middle));
    assert!(close(taller_bottom - footer_bottom, 10.0));

    let (wide, _) = position("box_wide", "top-left", "width: 100%; text-align: right");
    let (narrow, _) = position("box_narrow", "top-left", "width: 50%; text-align: right");
    assert!(close(wide - narrow, 110.0), "{wide} vs {narrow}");
}

#[test]
fn margin_boxes_paint_their_background_border_and_text_decoration() {
    let dump = dump(
        "margin_box_paint",
        r#"<style>
            @page {
                size: 300px 300px; margin: 60px 40px;
                @top-left {
                    content: 'Head';
                    width: 100%;
                    background: #ccc;
                    border-bottom: 2px solid #000;
                    color: red;
                    text-decoration: underline;
                }
                @top-left-corner { content: ''; background: blue }
            }
        </style><p>Body</p>"#,
    );
    let rects = dump["paint"]["rects"].as_array().unwrap();
    let rect = |color| rects.iter().find(|r| r["color"] == color).unwrap();
    let geometry = |r: &Value| {
        ["x", "y", "width", "height"].map(|key| r[key].as_f64().unwrap())
    };
    assert_eq!(geometry(rect(serde_json::json!([204, 204, 204, 255]))), [40.0, 0.0, 220.0, 60.0]);
    assert_eq!(geometry(rect(serde_json::json!([0, 0, 0, 255]))), [40.0, 58.0, 220.0, 2.0]);
    assert_eq!(geometry(rect(serde_json::json!([0, 0, 255, 255]))), [0.0, 0.0, 40.0, 60.0]);

    let lines = dump["paint"]["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 1);
    let line = &lines[0];
    assert_eq!(line["color"], serde_json::json!([255, 0, 0, 255]));
    assert_eq!(line["from"][0], 40.0);
    assert!(line["to"][0].as_f64().unwrap() > 40.0);
}

#[test]
fn corner_margin_boxes_use_the_intersecting_page_margins() {
    let dump = dump(
        "margin_box_corners",
        r#"<style>
            @page {
                size: 300px 300px; margin: 60px 40px;
                @top-left-corner { content: 'C' }
                @top-right-corner { content: 'C' }
                @bottom-left-corner { content: 'C' }
                @bottom-right-corner { content: 'C' }
            }
        </style><p>Body</p>"#,
    );
    let corners: Vec<_> = dump["paint"]["text"].as_array().unwrap().iter()
        .filter(|run| run["ops"][0]["op"] == "artifact")
        .map(|run| (run["x"].as_f64().unwrap(), run["y"].as_f64().unwrap()))
        .collect();
    assert_eq!(corners.len(), 4);
    for (x, y) in corners {
        assert!((0.0..40.0).contains(&x) || close(x, 260.0));
        assert!((0.0..60.0).contains(&y) || (240.0..300.0).contains(&y));
    }
}

#[test]
fn margins_of_the_plain_rule_apply_to_all_pages() {
    let dump = dump(
        "plain",
        &format!("<style>{PAGE} {STYLE} p {{ break-after: page }}</style><p>a</p><p>b</p>"),
    );
    for page in 0..2 {
        let x = runs(&dump, page).iter().find(|run| !run.0).unwrap().1;
        assert!(close(x, 160.0 / 3.0), "{x}");
    }
}

#[test]
fn the_first_page_of_a_right_to_left_document_is_a_left_page() {
    let html = format!(
        "<html dir=rtl><style>{PAGE} {STYLE} \
         @page :right {{ margin-left: 20pt; margin-right: 60pt }} \
         @page :left {{ margin-left: 60pt; margin-right: 20pt }} \
         @page {{ @top-left {{ content: \"HEAD\" }} @top-center {{ content: none }} @bottom-center {{ content: none }} }} \
         p {{ break-after: page }}</style><body><p>a</p><p>b</p>"
    );
    let dump = dump("rtl_first_page", &html);
    let header_x = |page| {
        runs(&dump, page)
            .iter()
            .find(|run| run.0)
            .map(|run| run.1)
            .unwrap()
    };
    // the first page is on the left of the spread, with the binding on its right side
    assert!(close(header_x(0), 80.0), "{}", header_x(0));
    assert!(close(header_x(1), 80.0 / 3.0), "{}", header_x(1));
}

#[test]
fn right_to_left_text_in_margin_boxes_is_shaped_right_to_left() {
    let dump = dump(
        "margin_box_bidi",
        &format!(
            "<style>{PAGE} {STYLE} @page {{ @top-center {{ content: \"كليلة ودمنة\" }} \
             @bottom-center {{ content: none }} }}</style><p>x</p>"
        ),
    );
    let header = dump["paint"]["text"]
        .as_array()
        .unwrap()
        .iter()
        .find(|run| run["ops"][0]["op"] == "artifact")
        .expect("the header is drawn");
    // right-to-left glyphs are in visual order: the piece says that its text, which is in
    // logical order, was shaped right-to-left
    let paragraph = header;
    let piece = paragraph["pieces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|piece| piece["text"] == "كليلة ودمنة")
        .expect("the glyphs were shaped from the text");
    assert_eq!(piece["rtl"], true);
}

/// The number of glyphs of the margin boxes of a page.
fn margin_glyphs(dump: &Value, page: u64) -> Vec<usize> {
    runs(dump, page).into_iter().filter(|run| run.0).map(|run| run.2).collect()
}

#[test]
fn string_set_gives_the_running_header_its_text() {
    // every `h2` starts a page and sets the string `c` to its text
    let dump = dump(
        "string_set",
        "<style>@page { size: 300pt 300pt; margin: 50pt 40pt; \
           @top-center { content: string(c) } @bottom-center { content: string(c, last) } } \
         h2 { string-set: c content(text); break-before: page } p { margin: 0 }</style>\
         <h2>AAA</h2><p>x</p><h2>y</h2><h2>BB</h2><h2>CCCC</h2>",
    );
    assert_eq!(page_count(&dump), 4);
    // AAA, y, BB, CCCC: header and footer agree when a page sets the string once
    let expected = [3, 1, 2, 4];
    for (page, glyphs) in expected.into_iter().enumerate() {
        assert_eq!(margin_glyphs(&dump, page as u64), vec![glyphs, glyphs], "page {page}");
    }
}

#[test]
fn string_set_values_carry_over_pages_that_set_nothing() {
    let dump = dump(
        "string_carry",
        "<style>@page { size: 300pt 300pt; margin: 50pt 40pt; \
           @top-center { content: string(c) } @bottom-center { content: string(c, first-except) } } \
         h2 { string-set: c attr(title) } p { break-before: page; margin: 0 }</style>\
         <h2 title=\"abc\">h</h2><p>1</p><p>2</p>",
    );
    assert_eq!(page_count(&dump), 3);
    // page 0 sets the string, so first-except is empty there; the others start with "abc"
    assert_eq!(margin_glyphs(&dump, 0), vec![3]);
    assert_eq!(margin_glyphs(&dump, 1), vec![3, 3]);
    assert_eq!(margin_glyphs(&dump, 2), vec![3, 3]);
}

/// The texts of the margin boxes of a page, in the order they are drawn.
fn margin_texts(dump: &Value, page: u64) -> Vec<String> {
    dump["paint"]["text"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|run| run["page"] == page && run["ops"][0]["op"] == "artifact")
        .map(|run| {
            run["pieces"].as_array().unwrap().iter().map(|piece| piece["text"].as_str().unwrap()).collect::<String>()
        })
        .collect()
}

#[test]
fn string_set_writes_out_counters_at_the_element() {
    // the counters are those of the element after its own `counter-increment` and
    // `counter-reset`, in the style that is given, and `counters()` joins the nested ones
    let dump = dump(
        "string_counters",
        "<style>@page { size: 300pt 300pt; margin: 50pt 40pt; \
           @top-left { content: string(c) } @top-right { content: string(s) } } \
         body { counter-reset: chapter } p, h1, h2 { margin: 0 } \
         h1 { counter-increment: chapter; counter-reset: section; break-before: page; \
              string-set: c 'Chapter ' counter(chapter, upper-roman) ': ' content(text) } \
         h2 { counter-increment: section; string-set: s counters(chapter, '.') '.' counter(section) } \
         h2.x { counter-reset: section 6; break-before: page }</style>\
         <h1>One</h1><h2>a</h2><h1>Two</h1><h2>b</h2><h2>c</h2><p>x</p><h2 class=x>d</h2>",
    );
    assert_eq!(page_count(&dump), 3);
    assert_eq!(margin_texts(&dump, 0), ["Chapter I: One", "1.1"]);
    // the first value on the page (of `b`)
    assert_eq!(margin_texts(&dump, 1), ["Chapter II: Two", "2.1"]);
    // `d`, whose reset comes before its increment
    assert_eq!(margin_texts(&dump, 2), ["Chapter II: Two", "2.7"]);
}

#[test]
fn string_set_reads_the_text_of_before_and_after() {
    // the example of CSS GCPM 3, 1.1.1.1, with `content(after)`; the white space collapses as
    // with `white-space: normal`, a leader is not text, and an element without `::after` has
    // none
    let dump = dump(
        "string_before",
        "<style>@page { size: 300pt 300pt; margin: 50pt 40pt; \
           @top-left { content: string(header) } @top-right { content: string(s) } } \
         body { counter-reset: chapter } h1, h2 { margin: 0 } \
         h1 { counter-increment: chapter; string-set: header content(before) ':' content(text) content(after) } \
         h1::before { content: 'Chapter ' counter(chapter) } h1::after { content: '.' } \
         h2 { string-set: s '[' content(before) '|' content(after) ']' } \
         h2::before { content: '  a   ' leader(dotted) ' b' }</style>\
         <h1>Loomings</h1><h2>x</h2>",
    );
    assert_eq!(margin_texts(&dump, 0), ["Chapter 1:Loomings.", "[a b|]"]);
}

#[test]
fn string_set_writes_the_page_counter_as_the_margin_boxes_do() {
    // the numbers restart on the second page; `counter(page)` in a named string is the number
    // of the page where the element starts, like `counter(page)` in a margin box
    let dump = dump(
        "string_page_counter",
        "<style>@page { size: 300pt 300pt; margin: 50pt 40pt; \
           @top-left { content: string(c) } @top-right { content: counter(page, lower-roman) '/' counter(pages) } } \
         @page :nth(2) { counter-reset: page 6 } \
         h2 { string-set: c counter(page, lower-roman) '/' counter(pages); break-before: page }</style>\
         <h2>a</h2><h2>b</h2><h2>c</h2>",
    );
    assert_eq!(margin_texts(&dump, 0), ["i/3", "i/3"]);
    assert_eq!(margin_texts(&dump, 1), ["vii/3", "vii/3"]);
    assert_eq!(margin_texts(&dump, 2), ["viii/3", "viii/3"]);
}

#[test]
fn string_start_is_the_value_of_an_element_that_only_its_ancestors_come_before() {
    // the section that starts the second page starts with the `h2`; on the third page a
    // paragraph comes first, so the page has the value it starts with
    let dump = dump(
        "string_start",
        "<style>@page { size: 300pt 300pt; margin: 50pt 40pt; @top-center { content: string(c, start) } } \
         h2 { string-set: c content() } section { break-before: page }</style>\
         <p>0</p><h2>A</h2><section><h2>B</h2></section><section><p>x</p><h2>C</h2></section>",
    );
    assert_eq!(margin_texts(&dump, 0), Vec::<String>::new());
    assert_eq!(margin_texts(&dump, 1), ["B"]);
    assert_eq!(margin_texts(&dump, 2), ["B"]);
}

#[test]
fn string_set_with_a_counter_that_is_not_in_scope_reads_zero() {
    let dump = dump(
        "string_counter_zero",
        "<style>@page { size: 300pt 300pt; margin: 50pt 40pt; @top-center { content: string(c, last) } } \
         h2 { string-set: c counter(nothing) '/' counters(nothing, '.', lower-alpha) }</style><h2>h</h2>",
    );
    // (`lower-alpha` writes 0 in `decimal`, its fallback)
    assert_eq!(margin_texts(&dump, 0), ["0/0"]);
}

#[test]
fn long_header_text_wraps_instead_of_running_into_its_neighbours() {
    // The row of the headers is 220px wide. The centre text is wider than that, so it is broken
    // into lines in the width that the left box leaves it, and the left text keeps its place.
    let dump = dump(
        "wrapping_header",
        "<style>@page { size: 300px 300px; margin: 60px 40px; \
           @top-left { content: 'Left' } \
           @top-center { content: 'alpha beta gamma delta epsilon zeta eta theta iota kappa lambda' } \
           font: 12px serif } body { margin: 0 }</style><p>Body</p>",
    );
    let runs = dump["paint"]["text"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|run| run["page"] == 0 && run["ops"][0]["op"] == "artifact")
        .map(|run| run["x"].as_f64().unwrap())
        .collect::<Vec<_>>();
    // "Left" is one run, and the other text is in several lines
    assert!(runs.len() >= 3, "{runs:?}");
    assert!(runs.iter().all(|&x| x >= 40.0 - 0.01), "{runs:?}");
}

#[test]
fn blank_pages_have_rules_of_their_own() {
    // `break-before: right` skips a page: it is blank, and its header is dropped
    let dump = dump(
        "blank",
        &format!(
            "<style>{PAGE} {STYLE} @page :blank {{ @top-center {{ content: none }} }} \
             .r {{ break-before: right }}</style><p>a</p><p class=r>b</p>"
        ),
    );
    assert_eq!(page_count(&dump), 3);
    assert!(has_header(&dump, 0));
    assert!(!has_header(&dump, 1));
    assert!(has_header(&dump, 2));
}

#[test]
fn a_list_of_page_selectors_selects_each_of_them() {
    let dump = dump(
        "selector_list",
        &format!(
            "<style>{PAGE} {STYLE} @page chapter, @page appendix {{ @top-center {{ content: none }} }} \
             .c {{ page: chapter }} .d {{ page: appendix }}</style>\
             <p>a</p><div class=c><p>b</p></div><div class=d><p>c</p></div>"
        ),
    );
    assert_eq!(page_count(&dump), 3);
    assert!(has_header(&dump, 0));
    assert!(!has_header(&dump, 1));
    assert!(!has_header(&dump, 2));
}

/// The names that the pages have, of `a`, `b` and `c`: a page of the name `a` has a header of one
/// letter, and so on.
fn names(name: &str, body: &str) -> String {
    let rule = |name: &str, header: &str| format!("@page {name} {{ @top-center {{ content: \"{header}\" }} }}");
    let rules = [("", "-----"), ("a", "x"), ("b", "xx"), ("c", "xxx")].map(|(name, header)| rule(name, header));
    let dump = dump(name, &format!("<style>@page {{ size: 300pt 300pt; margin: 50pt 40pt }} {} {STYLE} \
        .a {{ page: a }} .b {{ page: b }} .c {{ page: c }}</style>{body}", rules.join(" ")));
    (0..page_count(&dump))
        .map(|page| {
            let header = runs(&dump, page).iter().filter(|run| run.0).map(|run| run.2).sum::<usize>();
            match header { 1 => 'a', 2 => 'b', 3 => 'c', _ => '-' }
        })
        .collect()
}

#[test]
fn the_first_and_the_last_box_say_what_page_their_parent_is_on() {
    // https://www.w3.org/TR/css-page-3/#using-named-pages
    assert_eq!(names("start", "<div>1</div><div><div class=b><p class=a>2</p></div>3</div>"), "-a-");
    assert_eq!(names("end", "<div>1<div class=b>2</div></div><div>3</div>"), "-b-");
    // the names that are compared are the ones of the innermost boxes, which are the same here
    assert_eq!(names("same_inside", "<div class=a>1</div><div class=b><div class=c><p class=a>2</p></div></div>"), "a");
    assert_eq!(names("same_table", "<div class=a>1</div><div><table class=a><tr><td>2</table></div>"), "a");
    // a box that is out of the flow does not count
    assert_eq!(
        names("absolute", "<div class=a>1</div><div class=b><div style='position: absolute'>x</div><p class=a>2</p></div>"),
        "a"
    );
}

#[test]
fn the_first_page_has_the_name_of_the_first_box() {
    assert_eq!(names("first", "<div><div class=a>1</div></div><p>2</p>"), "a-");
    // also if the boxes around it are not split over the pages
    assert_eq!(names("first_in_height", "<div style='height: 100%'><div style='height: 50px'><p class=b>1</p></div></div>"), "b");
}

#[test]
fn a_page_name_does_not_apply_to_floats_flex_items_and_cells() {
    assert_eq!(names("float_first", "<div class=a style='float: left'>1</div><p class=b>2</p>"), "b");
    assert_eq!(names("float_between", "<p class=a>1</p><div class=b style='float: left'>2</div><p class=a>3</p>"), "a");
    assert_eq!(names("float_break", "<p class=a>1</p><div class=b style='float: left'>2</div><p class=c>3</p>"), "ac");
    // a page that starts with a float is one of the text in front of it
    let float = "<div class=b style='float: left; height: 30px'>2</div>";
    assert_eq!(names("float_new_page", &format!("<p class=a style='height: 260px'>1</p>{float}<p class=a>3</p>")), "aa");
    let column = "style='display: flex; flex-direction: column'";
    assert_eq!(names("flex_items", &format!("<p>1</p><div {column}><p class=a>2</p><p class=b>3</p></div><p>4</p>")), "-");
    // (it applies to the blocks in an item)
    assert_eq!(
        names("in_flex_item", &format!("<div {column}><div><p class=a>2</p><p class=b>3</p></div></div>")).len(),
        2
    );
    let cell = |display: &str| format!("<p>1</p><div style='display: {display}'><p class=a>2</p></div><p>3</p>");
    assert_eq!(names("table_cell", &cell("table-cell")), "-");
    assert_eq!(names("anonymous_table_cell", &cell("table")), "-");
}

#[test]
fn a_named_page_goes_on_in_a_container_with_columns() {
    let columns = "<div style='columns: 2'><p class=b>1</p></div>";
    assert_eq!(names("columns", &format!("{columns}<p class=b>2</p>{columns}<p class=c>3</p>")), "bc");
    // the names of the boxes in it do not change the page
    let two = "<p class=a>1</p><p class=b>2</p>";
    assert_eq!(names("columns_of_two", &format!("<div style='columns: 2'>{two}</div><p class=b>3</p>")), "ab");
    assert_eq!(names("height_of_two", &format!("<div style='height: 60px'>{two}</div><p class=b>3</p>")), "ab");
}
