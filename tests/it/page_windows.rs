//! Pages are laid out through a window on the box tree (see `docs/pagination.md`): what the
//! paginator counts for a page is what the page has when it is laid out.

use crate::common;

use serde_json::Value;

fn run(name: &str, html: &str) -> (Value, String) {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("page_windows__{}.html", name));
    let output = dir.join(format!("page_windows__{}.pdf", name));
    let dump = dir.join(format!("page_windows__{}.json", name));
    std::fs::write(&input, html).unwrap();
    run_file(&input, &output, &dump)
}

fn run_file(input: &std::path::Path, output: &std::path::Path, dump: &std::path::Path) -> (Value, String) {
    let out = common::umbruch()
        .unwrap()
        .env("RUST_LOG", "warn")
        .args(["--no-system-fonts", "--dump-layout"])
        .arg(dump)
        .arg(input)
        .arg(output)
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{}", log);
    (serde_json::from_str(&std::fs::read_to_string(dump).unwrap()).unwrap(), log)
}

fn elements<'a>(node: &'a Value, tag: &str, found: &mut Vec<&'a Value>) {
    if node["tag"] == tag && node["border_box"].is_object() {
        found.push(node);
    }
    for child in node["children"].as_array().into_iter().flatten() {
        elements(child, tag, found);
    }
}

fn number(value: &Value, key: &str) -> f64 {
    value["border_box"][key].as_f64().unwrap()
}

#[test]
fn the_height_of_a_page_is_what_the_paginator_counted_in_every_document() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut documents: Vec<std::path::PathBuf> = std::fs::read_dir(root.join("tests/documents"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "html"))
        .collect();
    for entry in std::fs::read_dir(root.join("gallery")).unwrap() {
        let index = entry.unwrap().path().join("index.html");
        if index.exists() {
            documents.push(index);
        }
    }
    assert!(documents.len() > 20);
    let dir = crate::common::tmp_dir(module_path!());
    // (every document is rendered on its own: they are run on all cores)
    let numbered: Vec<_> = documents.iter().enumerate().collect();
    let logs = common::par_map(&numbered, |(number, document)| {
        let (_, log) = run_file(
            document,
            &dir.join(format!("page_windows_doc{number}.pdf")),
            &dir.join(format!("page_windows_doc{number}.json")),
        );
        log
    });
    for ((_, document), log) in numbered.iter().zip(&logs) {
        assert!(!log.contains("the paginator counted"), "{}: {}", document.display(), log);
    }
}

#[test]
fn a_table_is_split_between_its_rows_and_the_rows_move_to_the_top_of_the_page() {
    let rows = "<tr><td>row</td></tr>".repeat(8);
    let (dump, log) = run(
        "table",
        &format!(
            "<style>@page {{ size: 300px 300px; margin: 20px; }} body {{ margin: 0 }}
             p {{ margin: 0; height: 100px }} td {{ height: 50px; padding: 0 }}</style>
             <p></p><table>{rows}</table><p></p>"
        ),
    );
    assert!(!log.contains("the paginator counted"), "{log}");
    let mut found = vec![];
    elements(&dump["document"], "tr", &mut found);
    let pages: Vec<u64> = found.iter().map(|row| row["page"].as_u64().unwrap()).collect();
    // 260px of content: the paragraph and three rows, then five rows on a page, then the rest
    assert_eq!(pages, [0, 0, 0, 1, 1, 1, 1, 1], "{pages:?}");
    assert_eq!(number(found[3], "y"), 20.0);
    // (the rows of a table are 2px apart)
    assert_eq!(number(found[7], "y"), 20.0 + 4.0 * 52.0);
}

#[test]
fn a_box_with_a_padding_that_starts_a_page_has_its_padding_on_that_page() {
    let (dump, _) = run(
        "padding",
        "<style>@page { size: 300px 300px; margin: 20px; } body { margin: 0 }
         .a { height: 200px } .b { padding: 10px; margin-top: 30px }</style>
         <div class=a></div><div class=b><p style=\"margin:0;height:100px\"></p></div>",
    );
    let mut found = vec![];
    elements(&dump["document"], "div", &mut found);
    let b = found.iter().find(|div| div["class"] == "b").unwrap();
    // the margin in front of the break is discarded, the padding is part of the box
    assert_eq!(b["page"].as_u64(), Some(1));
    assert_eq!(number(b, "y"), 20.0);
    assert_eq!(number(b, "height"), 120.0);
}

#[test]
fn the_margin_behind_a_forced_break_is_kept_and_the_one_in_front_of_it_is_dropped() {
    let (dump, _) = run(
        "forced_break_margins",
        "<style>@page { size: 300px 300px; margin: 20px; } body { margin: 0 }
         .a { height: 50px; margin-bottom: 40px } .b { height: 50px; margin-top: 10px; break-before: page }</style>
         <div class=a></div><div class=b></div>",
    );
    let mut found = vec![];
    elements(&dump["document"], "div", &mut found);
    let b = found.iter().find(|div| div["class"] == "b").unwrap();
    // (CSS Fragmentation 3, 5.2) the 40px in front of the break do not push the box down,
    // its own 10px do
    assert_eq!(b["page"].as_u64(), Some(1));
    assert_eq!(number(b, "y"), 30.0);
}

#[test]
fn a_paragraph_on_the_first_page_is_broken_for_the_margins_of_the_first_page() {
    let text = "the quick brown fox jumps over the lazy dog ".repeat(60);
    let (dump, log) = run(
        "lines",
        &format!(
            "<style>@page {{ size: 300pt 200pt; margin: 20pt; }} @page :first {{ margin: 20pt 60pt; }}
             body {{ margin: 0; font: 12pt/20pt sans-serif }} p {{ margin: 0; orphans: 1; widows: 1 }}</style>
             <p>{text}</p>"
        ),
    );
    assert!(!log.contains("the paginator counted"), "{log}");
    let mut found = vec![];
    elements(&dump["document"], "p", &mut found);
    // the first page is 180pt wide, the others 260pt
    assert_eq!(found[0]["page"].as_u64(), Some(0));
    let width = number(found[0], "width") * 0.75;
    assert!((width - 180.0).abs() < 0.1, "{width}");
}

/// A table of full width whose rows continue on a page that is wider than the one it starts on:
/// the first page is 160px wide, the others 360px.
fn table_over_pages_of_different_widths(name: &str) -> (Value, String) {
    let cell = "<td>aaa bbb ccc ddd eee fff ggg hhh</td><td>b</td>";
    let rows = format!("<tr>{cell}</tr>").repeat(6);
    run(
        name,
        &format!(
            "<style>@page {{ size: 400px 300px; margin: 20px }} @page :first {{ margin: 20px 120px }}
             body {{ margin: 0; font: 20px/20px sans-serif }}
             table {{ width: 100%; border-collapse: separate }} td {{ padding: 0 }}</style>
             <table>{rows}</table>"
        ),
    )
}

#[test]
fn the_rows_of_a_table_on_a_page_of_another_width_are_laid_out_for_that_page() {
    let (dump, log) = table_over_pages_of_different_widths("table_widths");
    // the height that the paginator counted for the rows of the second page is the one that they
    // have there
    assert!(!log.contains("the paginator counted"), "{log}");
    let mut rows = vec![];
    elements(&dump["document"], "tr", &mut rows);
    assert_eq!(rows.len(), 6);
    let first: Vec<_> = rows.iter().filter(|row| row["page"] == 0).collect();
    let later: Vec<_> = rows.iter().filter(|row| row["page"] == 1).collect();
    assert!(!first.is_empty() && !later.is_empty());
    // the table is as wide as its page, so the rows are 200px wider on the page that is wider
    assert!((number(later[0], "width") - number(first[0], "width") - 200.0).abs() < 0.01);
    // and the text of a cell breaks for the width of the cell on its page
    assert!(number(first[0], "height") > number(later[0], "height"));
}

#[test]
#[ignore = "the columns of a split table are laid out again for every page (the table is laid out whole at \
            the width of each page, and the window shows Taffy all its cells); keeping the columns of the \
            page where the table starts needs the tracks to be pinned in the style of the window and the \
            extents of the rows to be asked at those tracks (step 6 of the order of work in \
            docs/pagination.md)"]
fn the_columns_of_a_table_stay_the_ones_of_the_page_where_it_starts() {
    let (dump, _) = table_over_pages_of_different_widths("table_columns");
    let mut cells = vec![];
    elements(&dump["document"], "td", &mut cells);
    let widths = |page: u64| -> Vec<f64> {
        cells.iter().filter(|cell| cell["page"] == page).map(|cell| number(cell, "width")).collect()
    };
    let (first, later) = (widths(0), widths(1));
    assert!(!first.is_empty() && !later.is_empty());
    assert!((first[0] - later[0]).abs() < 0.01 && (first[1] - later[1]).abs() < 0.01, "{first:?} {later:?}");
}

/// A document of pages 300px by 400px whose body is `body`, for the floats beside the text.
fn floats_document(body: &str) -> String {
    format!(
        "<style>@page {{ size: 300px 400px; margin: 0 }} body, p, div {{ margin: 0; padding: 0 }}
         body {{ font: 16px/20px sans-serif }}
         .left {{ float: left; width: 100px; height: 200px }}
         .right {{ float: right; width: 100px; height: 100px }}</style>{body}"
    )
}

/// The height of the paragraph with the id `id` and the page that it is on.
fn paragraph(dump: &Value, id: &str) -> (u64, f64) {
    let mut found = vec![];
    elements(&dump["document"], "p", &mut found);
    let p = found.iter().find(|p| p["id"] == id).unwrap_or_else(|| panic!("no paragraph {id}"));
    (p["page"].as_u64().unwrap(), number(p, "height"))
}

const FLOAT_TEXT: &str = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi \
    rho sigma tau upsilon phi chi psi omega alpha beta gamma delta epsilon zeta eta theta iota kappa";

#[test]
fn a_float_on_the_page_before_does_not_make_the_lines_of_a_paragraph_narrower() {
    // The float hangs below the paragraph in front of it, and beside the next two paragraphs in
    // the layout of the whole document. They start the next page, which does not have the float:
    // the paginator counts their lines at the full width, as the page has them. (The last one
    // reaches below the float, which is not counted on the page in front of the end otherwise.)
    let (dump, log) = run(
        "float_before",
        &floats_document(&format!(
            "<div style=\"height: 150px\"></div><p>alpha beta</p><div class=left></div>
             <p id=p style=\"break-before: page\">{FLOAT_TEXT}</p><p id=q>{FLOAT_TEXT} {FLOAT_TEXT}</p>"
        )),
    );
    assert!(!log.contains("the paginator counted"), "{log}");
    let (reference, _) = run(
        "float_before_reference",
        &floats_document(&format!("<p id=p>{FLOAT_TEXT}</p><p id=q>{FLOAT_TEXT} {FLOAT_TEXT}</p>")),
    );
    for id in ["p", "q"] {
        let (page, height) = paragraph(&dump, id);
        assert_eq!(page, 1);
        assert_eq!(height, paragraph(&reference, id).1, "{id}");
    }
}

#[test]
fn a_float_on_the_page_narrows_the_lines_and_one_on_the_page_before_does_not() {
    // In the layout of the whole document the paragraph is beside both floats; on its page only
    // the one at the right is.
    let (dump, log) = run(
        "float_kept",
        &floats_document(&format!(
            "<div style=\"height: 150px\"></div><p>alpha beta</p><div class=left></div>
             <div class=right style=\"break-before: page\"></div><p id=p>{FLOAT_TEXT} {FLOAT_TEXT}</p>"
        )),
    );
    assert!(!log.contains("the paginator counted"), "{log}");
    let (reference, _) =
        run("float_kept_reference", &floats_document(&format!("<div class=right></div><p id=p>{FLOAT_TEXT} {FLOAT_TEXT}</p>")));
    let (page, height) = paragraph(&dump, "p");
    assert_eq!(page, 1);
    assert_eq!(height, paragraph(&reference, "p").1);
    // (and the float at the right does make it narrower: it has more lines than without it)
    let (alone, _) = run("float_kept_alone", &floats_document(&format!("<p id=p>{FLOAT_TEXT} {FLOAT_TEXT}</p>")));
    assert!(height > paragraph(&alone, "p").1, "{height}");
}

/// How many pages a document has that ends with `last` behind 60px of content, on pages of 100px.
fn pages_with_last(name: &str, last: &str) -> usize {
    let (dump, log) = run(
        name,
        &format!(
            "<style>@page {{ size: 200px 100px; margin: 0 }} body {{ margin: 0 }} .lead {{ height: 60px }}
             .row {{ margin-bottom: 8px }} .row div {{ height: 36px }}</style><div class=lead></div>{last}"
        ),
    );
    assert!(!log.contains("the paginator counted"), "{name}: {log}");
    let mut found = vec![];
    elements(&dump["document"], "div", &mut found);
    1 + found.iter().map(|div| div["page"].as_u64().unwrap() as usize).max().unwrap()
}

#[test]
fn the_margin_at_the_end_of_the_document_does_not_make_a_page() {
    // 60px and 36px fit on the page, and only the margin behind them does not (#280). Chromium has
    // one page for each of these, too.
    for (name, last) in [
        ("last_flex", "<div class=row style='display: flex'><div>x</div></div>"),
        ("last_grid", "<div class=row style='display: grid'><div>x</div></div>"),
        ("last_block", "<div class=row><div></div></div>"),
        ("last_nested", "<section><section><div class=row><div></div></div></section></section>"),
        ("last_in_bfc", "<section style='overflow: hidden'><div class=row><div></div></div></section>"),
        ("last_two_margins", "<section style='margin-bottom: 20px'><div class=row><div></div></div></section>"),
    ] {
        assert_eq!(pages_with_last(name, last), 1, "{name}");
    }
    // the padding behind the margin is not a margin, and has no room
    let padded = "<section style='padding-bottom: 1px'><div class=row><div></div></div></section>";
    assert_eq!(pages_with_last("last_padded", padded), 2);
}

/// A float with margins of 10px at the top and 12px at the bottom after `above` px of content and
/// a paragraph, with text beside it and behind it.
fn float_with_margins(name: &str, above: u32) -> (Value, String) {
    run(
        name,
        &format!(
            "<style>@page {{ size: 300px 400px; margin: 0 }} body, p, div {{ margin: 0; padding: 0 }}
             body {{ font: 16px/20px sans-serif }}
             .f {{ float: left; width: 120px; height: 40px; margin: 10px 8px 12px }}</style>
             <div style=\"height: {above}px\"></div><p>{FLOAT_TEXT}</p><div class=f></div>
             <p>{FLOAT_TEXT} {FLOAT_TEXT} {FLOAT_TEXT}</p><p>{FLOAT_TEXT} {FLOAT_TEXT}</p>"
        ),
    )
}

#[test]
fn a_float_that_starts_a_page_keeps_its_margin_and_the_text_beside_it_starts_at_the_top() {
    // The page breaks in front of the float. The float does not move the text behind it down, so
    // that text starts at the top of the page and the float's margin is beside it: the paginator
    // counts the text from the top, not from the margin less.
    let (dump, log) = float_with_margins("float_margin_top", 297);
    assert!(!log.contains("the paginator counted"), "{log}");
    let mut found = vec![];
    elements(&dump["document"], "div", &mut found);
    let float = found.iter().find(|div| div["class"] == "f").unwrap();
    assert_eq!(float["page"].as_u64(), Some(1));
    // (the margin of a float does not collapse, and it is not truncated at the break)
    assert_eq!(number(float, "y"), 10.0);
}

/// A document with floats of 100px by 120px on pages of 300px by 400px, after 200px of content.
/// (`.stay` keeps a paragraph on the page of the float in front of it.)
fn with_floats(name: &str, css: &str, body: &str) -> (Value, String) {
    let t = [FLOAT_TEXT; 4].join(" ");
    run(
        name,
        &format!(
            "<style>@page {{ size: 300px 400px; margin: 0 }} body, p, div, h2 {{ margin: 0; padding: 0 }}
             body {{ font: 16px/20px sans-serif }}
             .f {{ float: left; clear: left; width: 100px; height: 120px }} .stay {{ break-before: avoid }} {css}</style>
             <div style=\"height: 200px\"></div>{}",
            body.replace("TEXT", &t)
        ),
    )
}

/// The page and the top of the box with the id `id`.
fn place_of(dump: &Value, tag: &str, id: &str) -> (u64, f64) {
    let mut found = vec![];
    elements(&dump["document"], tag, &mut found);
    let element = found.iter().find(|element| element["id"] == id).unwrap();
    (element["page"].as_u64().unwrap(), number(element, "y"))
}

#[test]
fn a_float_that_clears_one_on_the_page_before_is_at_the_top_of_its_page() {
    // (#329: the clearance of the second float was taken off the text beside it, although the page
    // did not have it, and the last lines of the page were below its bottom)
    for (name, css) in [("clear", ""), ("clear_margins", ".f { margin: 6px 8px 9px } p { margin: 10px 0 }")] {
        let body = "<div class=f></div><p class=stay>alpha</p><div class=f id=second></div><p id=text>TEXT</p><p>TEXT</p>";
        let (dump, log) = with_floats(name, css, body);
        assert!(!log.contains("the paginator counted"), "{name}: {log}");
        // (the margin of the float is kept at the top of the page, the one of the text is not)
        assert_eq!(place_of(&dump, "div", "second"), (1, if css.is_empty() { 0.0 } else { 6.0 }));
        assert_eq!(place_of(&dump, "p", "text"), (1, 0.0));
    }
}

#[test]
fn what_follows_a_float_that_starts_a_page_is_below_it_if_it_clears_it() {
    let float = "<div style='height: 100px'></div><div class=f id=float></div>";
    // a heading that clears the float, and a box that contains the float
    for (name, body) in [
        ("clear_heading", format!("{float}<h2 id=next style='clear: both'>beta</h2><p>TEXT</p><p>TEXT</p>")),
        ("contained", format!("<section style='overflow: hidden'>{float}</section><h2 id=next>beta</h2><p>TEXT</p><p>TEXT</p>")),
    ] {
        let (dump, log) = with_floats(name, "", &body);
        assert!(!log.contains("the paginator counted"), "{name}: {log}");
        assert_eq!(place_of(&dump, "div", "float"), (1, 0.0), "{name}");
        assert_eq!(place_of(&dump, "h2", "next"), (1, 120.0), "{name}");
    }
}

#[test]
fn a_float_that_reaches_below_the_text_beside_it_is_on_the_page() {
    // (#330) at a forced break, and at the end of a box and of the document
    for (name, body) in [
        ("reach_forced", "<div class=f></div><p class=stay>alpha</p><p style='break-before: page'>beta</p>"),
        ("reach_section", "<div class=f></div><section><p class=stay>alpha</p><div class=f id=last></div></section><p>TEXT</p>"),
        ("reach_end", "<div class=f></div><p class=stay>alpha</p><div class=f id=last></div>"),
    ] {
        let (dump, log) = with_floats(name, "", body);
        assert!(!log.contains("the paginator counted"), "{name}: {log}");
        if body.contains("id=last") {
            assert_eq!(place_of(&dump, "div", "last"), (1, 0.0), "{name}");
        }
    }
}
