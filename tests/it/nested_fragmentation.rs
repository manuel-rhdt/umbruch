//! A column is a fragmentation container like a page is: tables, grids, flex containers and containers
//! with columns are split over columns as they are over pages, however deep they are in each other
//! (see `docs/pagination.md`, "One kind of fragmentation container").
//!
//! The pages are 400px by 200px without margins, and all the boxes that are counted are painted
//! in a colour. All lengths are CSS px.

use crate::common;

use serde_json::Value;

struct Layout {
    dump: Value,
    log: String,
}

/// Where a box is painted: the page, then x and y.
type Place = (u64, i64, i64);

/// Lays a document out, and checks that nothing is lost at the bottom of a page and that the pages
/// have what the paginator has planned for them.
fn layout(name: &str, style: &str, body: &str) -> Layout {
    let layout = layout_with_warnings(name, style, body);
    let log = &layout.log;
    assert!(!log.contains("the content below the page is not printed"), "{log}");
    assert!(!log.contains("but the paginator counted"), "{log}");
    layout
}

fn layout_with_warnings(name: &str, style: &str, body: &str) -> Layout {
    let dir = crate::common::tmp_dir(module_path!());
    let [input, output, dump] = ["html", "pdf", "json"].map(|kind| dir.join(format!("{name}.{kind}")));
    let html = format!(
        "<!doctype html><style>@page {{ size: 400px 200px; margin: 0 }} body {{ margin: 0 }}
         .two {{ columns: 2; column-gap: 0 }} .auto {{ column-fill: auto }}
         table {{ border-spacing: 0; width: 100% }} td, th {{ padding: 0 }}
         i {{ display: block; height: 20px; background: #00f }} b {{ display: block; height: 20px; background: #f00 }}
         {style}</style>{body}"
    );
    std::fs::write(&input, html).unwrap();
    let out = common::umbruch()
        .unwrap()
        .env("RUST_LOG", "warn")
        .args(["--no-system-fonts", "--dump-layout"])
        .args([&dump, &input, &output])
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{log}");
    Layout { dump: serde_json::from_str(&std::fs::read_to_string(dump).unwrap()).unwrap(), log }
}

const BLUE: [u8; 3] = [0, 0, 255];
const RED: [u8; 3] = [255, 0, 0];

impl Layout {
    /// The places of the boxes of a colour, in the order that they are painted.
    fn painted(&self, color: [u8; 3]) -> Vec<Place> {
        let color = serde_json::json!([color[0], color[1], color[2], 255]);
        let rects = self.dump["paint"]["rects"].as_array().unwrap().iter().filter(|rect| rect["color"] == color);
        rects
            .map(|rect| {
                let get = |key: &str| rect[key].as_f64().unwrap().round() as i64;
                (rect["page"].as_u64().unwrap(), get("x"), get("y"))
            })
            .collect()
    }
}

/// The places of `count` boxes that are 20px high, which fill columns of the lefts `x`, from `top` down to
/// the bottom of the page, and then the ones of the next page.
fn filled(count: usize, x: &[i64], top: i64) -> Vec<Place> {
    let columns = (0..).flat_map(|page| x.iter().map(move |&x| (page, x)));
    columns.flat_map(|(page, x)| (0..(200 - top) / 20).map(move |row| (page, x, top + 20 * row))).take(count).collect()
}

fn boxes(count: usize) -> String {
    "<i></i>".repeat(count)
}

fn rows(count: usize) -> String {
    "<tr><td><i></i></td></tr>".repeat(count)
}

#[test]
fn a_container_in_a_column_is_split_over_the_columns_and_the_pages() {
    // ten boxes in a column, four of the inner columns on a page
    let body = format!("<div class='two auto'><div class='two auto'>{}</div></div>", boxes(60));
    let layout = layout("columns_in_columns", "", &body);
    assert_eq!(layout.painted(BLUE), filled(60, &[0, 100, 200, 300], 0));
}

#[test]
fn containers_are_split_three_deep() {
    let body = format!("<div class='two auto'><div class='two auto'><div class='two auto'>{}</div></div></div>", boxes(110));
    let layout = layout("three_deep", "", &body);
    assert_eq!(layout.painted(BLUE), filled(110, &[0, 50, 100, 150, 200, 250, 300, 350], 0));
}

#[test]
fn the_columns_around_a_container_are_balanced_with_what_is_in_it() {
    // 24 boxes in four columns, two of them in each of the outer ones
    let body = format!("<div class=two><div class=two>{}</div></div>", boxes(24));
    let layout = layout("balanced", "", &body);
    let places = layout.painted(BLUE);
    assert_eq!(places.len(), 24);
    assert_eq!(places.iter().map(|&(page, _, y)| (page, y)).max(), Some((0, 100)), "{places:?}");
}

#[test]
fn a_table_in_a_column_is_split_between_its_rows() {
    let layout = layout("table", "", &format!("<div class='two auto'><table>{}</table></div>", rows(35)));
    assert_eq!(layout.painted(BLUE), filled(35, &[0, 200], 0));
}

#[test]
fn every_column_repeats_the_header_and_the_footer_of_a_table() {
    let table = format!(
        "<table><thead><tr><th><b></b></th></tr></thead><tbody>{}</tbody><tfoot><tr><td><b></b></td></tr></tfoot></table>",
        rows(28)
    );
    let layout = layout("header", "", &format!("<div class='two auto'>{table}</div>"));
    // eight rows in a column, between the header and the footer
    let mut places = layout.painted(BLUE);
    places.sort();
    let expected: Vec<Place> = [(0, 0, 8), (0, 200, 8), (1, 0, 8), (1, 200, 4)]
        .into_iter()
        .flat_map(|(page, x, count)| (0..count).map(move |row| (page, x, 20 + 20 * row)))
        .collect();
    assert_eq!(places, expected);
    let mut repeated = layout.painted(RED);
    repeated.sort();
    let edges = [(0, 0, 180), (0, 200, 180), (1, 0, 180), (1, 200, 100)];
    assert_eq!(repeated, edges.into_iter().flat_map(|(page, x, bottom)| [(page, x, 0), (page, x, bottom)]).collect::<Vec<_>>());
}

#[test]
fn a_table_in_a_container_in_a_column_repeats_its_header() {
    let table = format!("<table><thead><tr><th><b></b></th></tr></thead><tbody>{}</tbody></table>", rows(40));
    let layout = layout("header_deep", "", &format!("<div class='two auto'><div class='two auto'>{table}</div></div>"));
    // nine rows in a column
    assert_eq!(layout.painted(BLUE), filled(40, &[0, 100, 200, 300], 20));
    assert_eq!(layout.painted(RED), [(0, 0, 0), (0, 100, 0), (0, 200, 0), (0, 300, 0), (1, 0, 0)]);
}

#[test]
fn a_row_that_is_taller_than_a_column_is_split() {
    let cell = format!("<td style='width: 50%'>{}</td>", boxes(29));
    // (a row is only looked at more closely if there is much text in it)
    let text = format!("<td style='font-size: 1px; line-height: 2px'>{}</td>", "word ".repeat(1500));
    let layout = layout("row", "", &format!("<div class='two auto'><table><tr>{cell}{text}</tr></table></div>"));
    let places = layout.painted(BLUE);
    assert_eq!(places, filled(29, &[0, 200], 0));
}

#[test]
fn a_grid_and_a_flex_container_in_a_column_are_split() {
    for (name, style) in [("grid", "display: grid"), ("flex", "display: flex; flex-direction: column")] {
        let items = "<div><i></i></div>".repeat(35);
        let layout = layout(name, "", &format!("<div class='two auto'><div style='{style}'>{items}</div></div>"));
        assert_eq!(layout.painted(BLUE), filled(35, &[0, 200], 0), "{name}");
    }
}

#[test]
fn a_column_break_in_a_grid_ends_a_column_and_not_a_page() {
    let grid = "<div style='display: grid'><i></i><i style='break-before: column'></i><i style='break-before: page'></i></div>";
    let in_columns = layout("column_break", "", &format!("<div class='two auto'>{grid}</div>"));
    assert_eq!(in_columns.painted(BLUE), [(0, 0, 0), (0, 200, 0), (1, 0, 0)]);
    let on_a_page = layout("no_column_break", "", grid);
    assert_eq!(on_a_page.painted(BLUE), [(0, 0, 0), (0, 0, 20), (1, 0, 0)]);
}

#[test]
fn a_page_break_in_a_container_in_a_column_ends_the_page() {
    let body = "<div class=two><div class=two><i></i><i style='break-before: page'></i></div></div>";
    assert_eq!(layout("page_break", "", body).painted(BLUE), [(0, 0, 0), (1, 0, 0)]);
}

#[test]
fn the_floats_of_a_container_in_a_column_wait_for_its_next_column() {
    // Ten boxes fill the first inner column, and the floats that are called for behind the last of them are at the top
    // of the ones that follow, on the next page if there is no other.
    for before in [10, 20, 30, 40] {
        let floats = "<b style='float: top; height: 60px'></b>".repeat(5);
        let inner = format!("<div class='two auto'>{}{floats}{}</div>", boxes(before), boxes(30));
        let layout = layout(&format!("floats_{before}"), "", &format!("<div class='two auto'>{inner}</div>"));
        assert_eq!(layout.painted(BLUE).len(), before + 30, "{before}");
        assert_eq!(layout.painted(RED).len(), 5, "{before}");
        let mut all: Vec<Place> = layout.painted(BLUE);
        all.extend(layout.painted(RED));
        all.sort();
        all.dedup();
        assert_eq!(all.len(), before + 35, "{before}: nothing is on something else");
    }
}

#[test]
fn a_footnote_in_a_container_in_a_column_is_in_the_column_of_its_call() {
    let note = "<p style='margin: 0; font: 10px/20px serif'>x<span class=note>note</span></p>";
    let inner = format!("<div class='two auto'>{}{note}{}</div>", boxes(30), boxes(18));
    let style = ".note { float: footnote }";
    let layout = layout("footnote", style, &format!("<div class='two auto'>{inner}</div>"));
    let at = |text: &str| -> (u64, f64, f64) {
        let lines = layout.dump["paint"]["text"].as_array().unwrap();
        let has = |line: &&Value| line["pieces"].as_array().unwrap().iter().any(|piece| piece["text"] == text);
        let line = lines.iter().find(has).expect(text);
        (line["page"].as_u64().unwrap(), line["x"].as_f64().unwrap(), line["y"].as_f64().unwrap())
    };
    let ((call, x, _), (page, note_x, y)) = (at("x"), at("note"));
    // (the column leaves the room for the note at its bottom)
    assert_eq!((call, page), (0, 0));
    assert!(x >= 200.0 && (note_x - x).abs() < 20.0 && y > 180.0, "{x} {note_x} {y}");
    assert_eq!(layout.painted(BLUE).len(), 48);
}

#[test]
fn a_row_beside_a_float_moves_to_the_next_column_as_a_whole() {
    // The row would be laid out for another width in the next column, which does not have the float: a cut of it
    // here would be somewhere else there.
    let words: String = (0..35).map(|number| format!("w{number} ")).collect();
    let float = "<div style='float: right; width: 60px; height: 100px'></div>";
    let grid = format!("<div style='display: grid; font: 10px/20px serif'><div>{words}</div></div>");
    let body = format!("<div class='two auto'>{}{float}{grid}</div>", boxes(6));
    let layout = layout("beside", "", &body);
    let on_page: Vec<String> = layout.dump["paint"]["text"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|line| line["pieces"].as_array().unwrap())
        .flat_map(|piece| piece["text"].as_str().unwrap().split_whitespace().map(str::to_owned).collect::<Vec<_>>())
        .collect();
    assert_eq!(on_page, words.split_whitespace().collect::<Vec<_>>());
    let lefts = layout.dump["paint"]["text"].as_array().unwrap().iter().map(|line| line["x"].as_f64().unwrap());
    assert!(lefts.min_by(f64::total_cmp) >= Some(200.0), "all of the row is in the second column");
}

/// A box that is on two columns of a container in an `inline-block` box has the border of its parts, as in any
/// other container.
#[test]
fn a_box_in_the_columns_of_an_inline_block_is_cut_between_them() {
    let of = |container: String| {
        let cut = format!("<div style='border: 5px solid #f00'>{}</div>", boxes(8));
        layout_with_warnings("inline_block", "", &container.replace("CUT", &cut)).painted(RED).len()
    };
    let plain = of("<div class=two style='width: 400px'>CUT</div>".into());
    let in_line = of("<div style='line-height: 0'><div class=two style='width: 400px; display: inline-block'>CUT</div></div>".into());
    assert_eq!(plain, in_line);
}

#[test]
fn a_page_with_only_a_float_has_nothing_of_the_container_that_goes_on_after_it() {
    // (a page that ends where it starts: the boxes of the page in front of it were printed on it again)
    let float = "<div style='float: top; float-reference: page; height: 190px'></div>";
    let after = |count, x: &[i64]| -> Vec<Place> {
        let places = filled(count, x, 0).into_iter();
        places.map(|(page, x, y)| (if page == 0 { 0 } else { page + 1 }, x, y)).collect()
    };
    let columns = format!("<div class='two auto'>{}{float}{}</div>", boxes(2), boxes(22));
    let nested = format!("<div class='two auto'><div class='two auto'>{}{float}{}</div></div>", boxes(2), boxes(46));
    let grid = format!("{float}<div style='display: grid'><div>{}</div></div>", boxes(14));
    let row = format!("{float}<table><tr><td>{}</table>", boxes(14));
    let rows = format!("{float}<table>{}</table>", "<tr><td><i></i>".repeat(14));
    for (name, body, expected) in [
        ("float_page_columns", columns, after(24, &[0, 200])),
        ("float_page_nested", nested, after(48, &[0, 100, 200, 300])),
        ("float_page_grid", grid, after(14, &[0])),
        ("float_page_row", row, after(14, &[0])),
        ("float_page_rows", rows, after(14, &[0])),
    ] {
        assert_eq!(layout(name, "", &body).painted(BLUE), expected, "{name}");
    }
}
