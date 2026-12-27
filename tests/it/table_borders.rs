//! The collapsing border model of tables (`border-collapse: collapse`), tested against the
//! layout dump: the boxes of the cells and the borders that are painted.

use crate::common;

use serde_json::Value;

fn dump(name: &str, style: &str, body: &str) -> Value {
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("table_borders_{}.html", name));
    let html = format!(
        r#"<html><head><style>body {{ font-family: "DejaVu Sans"; }} td {{ padding: 0 }} {}</style></head><body>{}</body></html>"#,
        style, body
    );
    std::fs::write(&input, html).unwrap();
    let output = common::umbruch()
        .unwrap()
        .arg("--dump-layout")
        .arg("-")
        .arg(&input)
        .arg(dir.join(format!("table_borders_{}.pdf", name)))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn element<'a>(dump: &'a Value, id: &str) -> &'a Value {
    fn find<'a>(node: &'a Value, id: &str) -> Option<&'a Value> {
        if node["id"] == id {
            return Some(node);
        }
        node["children"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(|child| find(child, id))
    }
    find(&dump["document"], id).unwrap_or_else(|| panic!("no element #{id}"))
}

/// `(x, y, width, height)` of the border box of an element.
fn border_box(dump: &Value, id: &str) -> (f64, f64, f64, f64) {
    let b = &element(dump, id)["border_box"];
    let get = |key: &str| b[key].as_f64().unwrap();
    (get("x"), get("y"), get("width"), get("height"))
}

/// The painted rectangles of the given color as `(x, y, width, height)`.
fn painted(dump: &Value, color: [u64; 3]) -> Vec<(f64, f64, f64, f64)> {
    dump["paint"]["rects"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|rect| {
            let c = rect["color"].as_array().unwrap();
            (0..3).all(|i| c[i].as_u64() == Some(color[i]))
        })
        .map(|rect| {
            let get = |key: &str| rect[key].as_f64().unwrap();
            (get("x"), get("y"), get("width"), get("height"))
        })
        .collect()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.01
}

const GRID: &str = r#"<table><tr><td id="a">a</td><td id="b">b</td></tr>
    <tr><td id="c">c</td><td id="d">d</td></tr></table>"#;

#[test]
fn adjacent_cells_share_their_borders() {
    let dump = dump(
        "grid",
        "table { border-collapse: collapse } td { border: 2px solid rgb(255, 0, 0) }",
        GRID,
    );
    let (ax, ay, aw, ah) = border_box(&dump, "a");
    let (bx, _, _, _) = border_box(&dump, "b");
    let (_, cy, _, _) = border_box(&dump, "c");
    // no spacing between the cells, and each has half of the shared border
    assert!(close(bx, ax + aw), "a ends at {}, b starts at {bx}", ax + aw);
    assert!(close(cy, ay + ah));
    assert!(close(element(&dump, "a")["border"]["right"].as_f64().unwrap(), 1.0));

    // 3 horizontal lines of 2 segments and 3 vertical lines of 2 segments, each painted once
    // with the full width
    let rects = painted(&dump, [255, 0, 0]);
    assert_eq!(rects.len(), 12, "{:?}", rects);
    for (_, _, width, height) in &rects {
        assert!(close(width.min(*height), 2.0), "{:?}", rects);
    }
    // the border between a and b is centered on their common edge
    let shared = rects
        .iter()
        .find(|&&(x, y, width, _)| close(x, bx - 1.0) && close(width, 2.0) && y < ay + 1.0)
        .expect("the border between a and b");
    assert!(shared.3 >= ah);
}

#[test]
fn the_wider_border_wins() {
    let dump = dump(
        "wider",
        "table { border-collapse: collapse; border: 6px solid rgb(0, 0, 255) }
         td { border: 2px solid rgb(255, 0, 0) }",
        &GRID.replace("<table>", r#"<table id="t">"#),
    );
    // the outer edges are the table's (4 sides of 2 segments), the inner ones the cells'
    assert_eq!(painted(&dump, [0, 0, 255]).len(), 8);
    assert_eq!(painted(&dump, [255, 0, 0]).len(), 4);
    // the table has half of its border outside of the cells, and no padding
    let (tx, _, _, _) = border_box(&dump, "t");
    let (ax, _, _, _) = border_box(&dump, "a");
    assert!(close(ax - tx, 3.0), "table at {tx}, first cell at {ax}");
}

#[test]
fn a_wider_row_border_wins_over_the_cell_borders() {
    let dump = dump(
        "row",
        "table { border-collapse: collapse }
         td { border: 2px solid rgb(255, 0, 0) }
         tr.first { border-bottom: 3px solid rgb(0, 128, 0) }",
        &GRID.replacen("<tr>", r#"<tr class="first">"#, 1),
    );
    // the line below the first row, painted by c and d on their top edges
    let green = painted(&dump, [0, 128, 0]);
    assert_eq!(green.len(), 2, "{:?}", green);
    let (_, cy, _, _) = border_box(&dump, "c");
    assert!(green.iter().all(|&(_, y, _, h)| close(y + h / 2.0, cy) && close(h, 3.0)));
}

#[test]
fn a_cell_border_wins_over_a_row_border_of_the_same_width() {
    let dump = dump(
        "row_tie",
        "table { border-collapse: collapse }
         td { border: 2px solid rgb(255, 0, 0) }
         tr.first { border-bottom: 2px solid rgb(0, 128, 0) }",
        &GRID.replacen("<tr>", r#"<tr class="first">"#, 1),
    );
    assert!(painted(&dump, [0, 128, 0]).is_empty());
}

#[test]
fn between_cells_the_one_to_the_left_or_top_wins() {
    let dump = dump(
        "tie",
        "table { border-collapse: collapse }
         td { border: 2px solid rgb(255, 0, 0) }
         #a { border-color: rgb(0, 128, 0) }
         #d { border-color: rgb(0, 0, 255) }",
        GRID,
    );
    // a wins all of its edges; d loses its top and left edges to b and c
    assert_eq!(painted(&dump, [0, 128, 0]).len(), 4);
    assert_eq!(painted(&dump, [0, 0, 255]).len(), 2);
}

#[test]
fn right_to_left_tables_prefer_the_cell_to_the_right() {
    let dump = dump(
        "rtl",
        "table { border-collapse: collapse }
         td { border: 2px solid rgb(255, 0, 0) }
         #a { border-color: rgb(0, 128, 0) }",
        r#"<table dir="rtl"><tr><td id="a">a</td><td id="b">b</td></tr></table>"#,
    );
    let (ax, _, _, _) = border_box(&dump, "a");
    let (bx, _, bw, _) = border_box(&dump, "b");
    assert!(close(ax, bx + bw), "a is right of b");
    // a (the first cell, at the right) wins the edge between the cells
    let green = painted(&dump, [0, 128, 0]);
    assert_eq!(green.len(), 4, "{:?}", green);
    assert!(green.iter().any(|&(x, _, w, _)| close(x + w / 2.0, ax)));
}

#[test]
fn cells_spanning_rows_and_columns_have_no_inner_borders() {
    let dump = dump(
        "spans",
        "table { border-collapse: collapse } td { border: 1px solid rgb(255, 0, 0) }",
        r#"<table><tr><td id="a" rowspan="2">a</td><td id="b" colspan="2">b</td></tr>
           <tr><td>c</td><td>d</td></tr></table>"#,
    );
    // one line per side of a cell: the top and left ones, and the bottom and right ones at the
    // edges of the table (a: 3, b: 3, c: 3, d: 4)
    let rects = painted(&dump, [255, 0, 0]);
    assert_eq!(rects.len(), 13, "{:?}", rects);
    // no line runs through the cells that span
    for (id, horizontal) in [("a", true), ("b", false)] {
        let (x, y, w, h) = border_box(&dump, id);
        let inside = |rx: f64, ry: f64, rw: f64, rh: f64| {
            if horizontal {
                ry > y + 1.0 && ry + rh < y + h - 1.0 && rx < x + w - 1.0 && rx + rw > x + 1.0
            } else {
                rx > x + 1.0 && rx + rw < x + w - 1.0 && ry < y + h - 1.0 && ry + rh > y + 1.0
            }
        };
        assert!(
            !rects.iter().any(|&(rx, ry, rw, rh)| inside(rx, ry, rw, rh)),
            "a line inside of {id}: {:?}",
            rects
        );
    }
}

#[test]
fn separated_borders_are_unchanged() {
    let dump = dump(
        "separate",
        "table { border-spacing: 4px } td { border: 2px solid rgb(255, 0, 0) }",
        GRID,
    );
    let (ax, _, aw, _) = border_box(&dump, "a");
    let (bx, _, _, _) = border_box(&dump, "b");
    assert!(close(bx - (ax + aw), 4.0));
    // every cell paints its own 4 borders
    assert_eq!(painted(&dump, [255, 0, 0]).len(), 16);
}

const PAIR: &str = r#"<table><tr><td id="a">a</td><td id="b">b</td></tr></table>"#;

/// Whether the border between `a` and `b` is painted in the color.
fn shared_edge_is(dump: &Value, color: [u64; 3]) -> bool {
    let (bx, _, _, _) = border_box(dump, "b");
    painted(dump, color).iter().any(|&(x, _, width, _)| close(x + width / 2.0, bx))
}

#[test]
fn of_borders_of_one_width_the_style_that_is_listed_first_wins() {
    // double, solid, dashed, dotted, ridge, outset, groove, inset
    let styles = ["double", "solid", "dashed", "dotted", "ridge", "outset", "groove", "inset"];
    for (i, winner) in styles.iter().enumerate() {
        for loser in &styles[i + 1..] {
            for swapped in [false, true] {
                let (left, right) = if swapped { (loser, winner) } else { (winner, loser) };
                let dump = dump(
                    "style_rank",
                    &format!(
                        "table {{ border-collapse: collapse }} td {{ border: 4px solid rgb(0, 0, 255) }} \
                         #a {{ border-right: 4px {left} rgb(255, 0, 0) }} \
                         #b {{ border-left: 4px {right} rgb(0, 255, 0) }}"
                    ),
                    PAIR,
                );
                let (red_wins, green_wins) = (shared_edge_is(&dump, [255, 0, 0]), shared_edge_is(&dump, [0, 255, 0]));
                let expected_red = !swapped;
                assert!(
                    red_wins == expected_red && green_wins == !expected_red,
                    "{winner} should win against {loser} ({left} | {right}), red {red_wins}, green {green_wins}"
                );
            }
        }
    }
}

#[test]
fn a_wider_border_wins_whatever_its_style() {
    let dump = dump(
        "wider_dotted",
        "table { border-collapse: collapse } td { border: 1px solid rgb(0, 0, 255) } \
         #a { border-right: 1px double rgb(255, 0, 0) } #b { border-left: 3px dotted rgb(0, 255, 0) }",
        PAIR,
    );
    assert!(shared_edge_is(&dump, [0, 255, 0]));
    assert!(!shared_edge_is(&dump, [255, 0, 0]));
}

#[test]
fn a_hidden_border_wins_over_all_others_and_removes_the_border() {
    for (left, right) in [("hidden", "solid"), ("solid", "hidden")] {
        let dump = dump(
            "hidden",
            &format!(
                "table {{ border-collapse: collapse }} td {{ border: 2px solid rgb(0, 0, 255) }} \
                 #a {{ border-right: 9px {left} rgb(255, 0, 0) }} \
                 #b {{ border-left: 9px {right} rgb(0, 255, 0) }}"
            ),
            PAIR,
        );
        assert!(!shared_edge_is(&dump, [255, 0, 0]), "{left} | {right}");
        assert!(!shared_edge_is(&dump, [0, 255, 0]), "{left} | {right}");
        assert!(!shared_edge_is(&dump, [0, 0, 255]), "{left} | {right}");
        // no space is left for it either
        let (ax, _, aw, _) = border_box(&dump, "a");
        let (bx, _, _, _) = border_box(&dump, "b");
        assert!(close(ax + aw, bx), "{left} | {right}");
        assert!(close(element(&dump, "a")["border"]["right"].as_f64().unwrap(), 0.0), "{left} | {right}");
    }
}

#[test]
fn a_border_of_the_style_none_loses_to_any_other() {
    let dump = dump(
        "none",
        "table { border-collapse: collapse } #a { border-right: 5px none rgb(255, 0, 0) } \
         #b { border-left: 1px solid rgb(0, 255, 0) }",
        PAIR,
    );
    assert!(shared_edge_is(&dump, [0, 255, 0]));
}

/// The horizontal borders between the header and the row behind it, on every page or in every column: where they
/// start from the left of it, how wide and high they are, and their color. The header is 20px high and at the top.
fn lines_below_the_header(name: &str, style: &str, table: &str, lefts: &[f64]) -> Vec<Vec<(i64, i64, i64, String)>> {
    let page = "@page { size: 440px 140px; margin: 0 } body { margin: 0; font: 10px/16px serif }
        table { border-collapse: collapse; width: 200px; table-layout: fixed } td, th { padding: 2px 0 }";
    let dump = dump(name, &format!("{page} {style}"), table);
    let rects = dump["paint"]["rects"].as_array().unwrap();
    let last = rects.iter().map(|rect| rect["page"].as_u64().unwrap()).max().unwrap_or(0);
    let places = (0..=last).flat_map(|page| lefts.iter().map(move |&left| (page, left)));
    places
        .map(|(page, left)| {
            let mut lines: Vec<_> = rects
                .iter()
                .filter_map(|rect| {
                    let [x, y, width, height] = ["x", "y", "width", "height"].map(|key| rect[key].as_f64().unwrap());
                    let is_line = height < 8.0 && width > 20.0 && (16.0..30.0).contains(&(y + height / 2.0));
                    (rect["page"] == page && is_line && x >= left - 5.0 && x < left + 200.0).then(|| {
                        let round = |value: f64| value.round() as i64;
                        (round(x - left), round(width), round(height), rect["color"].to_string())
                    })
                })
                .collect();
            lines.sort();
            lines
        })
        .collect()
}

fn header_and_rows(head: &str, rows: usize) -> String {
    let rows: String = (0..rows).map(|row| format!("<tr><td>{row}</td><td>b</td></tr>")).collect();
    format!("<table><thead><tr>{head}</tr></thead><tbody>{rows}</tbody></table>")
}

const HEAD: &str = "<th>a</th><th>b</th>";
const BLUE_LINE: &str = "[0,0,255,255]";
const GREEN_LINE: &str = "[0,255,0,255]";

/// The first row of a page had the border that it shares with the row on the page before, on top of the one of
/// the header.
#[test]
fn a_repeated_header_has_the_same_border_as_the_first_one() {
    let rows = header_and_rows(HEAD, 24);
    for (name, style, count) in [
        ("light", "td { border-bottom: 1px solid #f00 } th { border-bottom: 3px solid #00f }", 2),
        ("wide", "td { border-bottom: 5px solid #f00 } th { border-bottom: 2px solid #00f }", 2),
        ("none", "td { border-bottom: 2px solid #f00 }", 0),
        ("row_border", "tr { border-bottom: 1px solid #f00 } thead { border-bottom: 2px solid #00f }", 2),
        ("translucent", "td, th { border: 4px solid rgba(255, 0, 0, 0.4) }", 2),
        ("rtl_split", "table { direction: rtl } td { border: 1px solid #f00 } th:first-child { border: 3px solid #00f }", 2),
    ] {
        let lines = lines_below_the_header(name, style, &rows, &[0.0]);
        assert!(lines.len() >= 3, "{name}: {lines:?}");
        assert_eq!(lines[0].len(), count, "{name}: {lines:?}");
        assert!(lines.iter().all(|line| line == &lines[0]), "{name}: {lines:?}");
    }
    // in the columns of a container, too
    let columns = format!("<div style='columns: 2; column-gap: 40px; column-fill: auto; width: 440px'>{rows}</div>");
    let style = "td { border-bottom: 1px solid #f00 } th { border-bottom: 3px solid #00f }";
    let lines = lines_below_the_header("columns", style, &columns, &[0.0, 240.0]);
    let header = vec![(0, 100, 3, BLUE_LINE.to_string()), (100, 100, 3, BLUE_LINE.to_string())];
    assert!(lines.len() >= 4 && lines[..4].iter().all(|line| line == &header), "{lines:?}");
}

#[test]
fn the_borders_of_the_first_row_of_a_page_count_against_the_ones_of_the_repeated_header() {
    let page_of = |name: &str, style: &str, head: &str, rows: &str| {
        let table = format!("<table><thead><tr>{head}</tr></thead>{rows}</table>");
        let style = format!("{style} .next {{ break-before: page }}");
        lines_below_the_header(name, &style, &table, &[0.0])[1].clone()
    };
    let line = |x: i64, width: i64, height: i64, color: &str| (x, width, height, color.to_string());
    let rows = "<tr><td>1</td><td>b</td></tr><tr class=next><td>2</td><td>b</td></tr>";
    let thin = "td { border-bottom: 1px solid #f00 } th { border-bottom: 2px solid #00f }";
    // of a cell, of a row and of a row group
    let both = vec![line(0, 100, 4, GREEN_LINE), line(100, 100, 4, GREEN_LINE)];
    assert_eq!(page_of("cell", &format!("{thin} .next td {{ border-top: 4px solid #0f0 }}"), HEAD, rows), both);
    assert_eq!(page_of("row", &format!("{thin} .next {{ border-top: 4px solid #0f0 }}"), HEAD, rows), both);
    let groups = "<tbody><tr><td>1</td><td>b</td></tr></tbody><tbody class=next><tr><td>2</td><td>b</td></tr></tbody>";
    assert_eq!(page_of("group", &format!("{thin} .next {{ border-top: 4px solid #0f0 }}"), HEAD, groups), both);
    // each column on its own, also below a cell that spans them
    let one = format!("{thin} .next td:last-child {{ border-top: 4px solid #0f0 }}");
    let mixed = vec![line(0, 100, 2, BLUE_LINE), line(100, 100, 4, GREEN_LINE)];
    assert_eq!(page_of("column", &one, HEAD, rows), mixed);
    assert_eq!(page_of("spanned", &one, "<th colspan=2>a</th>", rows), mixed);
    // the header has its own border where the row has no cell
    let ragged = "<tr><td>1</td><td>b</td></tr><tr class=next><td>2</td></tr>";
    let header = vec![line(0, 100, 2, BLUE_LINE), line(100, 100, 2, BLUE_LINE)];
    assert_eq!(page_of("ragged", thin, HEAD, ragged), header);
}

/// A row that goes on on the page has no border at its top there, so the one below the header is the header's.
#[test]
fn a_header_above_the_rest_of_a_row_has_its_own_border() {
    let text = "word ".repeat(120);
    let table = format!("<table><thead><tr>{HEAD}</tr></thead><tr><td>{text}</td><td>b</td></tr></table>");
    let style = "td { border-top: 5px solid #f00 } th { border-bottom: 2px solid #00f }";
    let lines = lines_below_the_header("rest", style, &table, &[0.0]);
    let header = vec![(0, 100, 2, BLUE_LINE.to_string()), (100, 100, 2, BLUE_LINE.to_string())];
    assert!(lines.len() >= 3 && lines[1..].iter().all(|line| line == &header), "{lines:?}");
}

/// The horizontal lines of the pages, from the top: how high they are and their color. The lines of a row are
/// one line if they are the same.
fn lines_of_the_pages(name: &str, style: &str, table: &str) -> Vec<Vec<(i64, String)>> {
    let page = "@page { size: 200px 140px; margin: 10px 0 } body { margin: 0; font: 10px/16px serif }
        table { border-collapse: collapse; width: 200px } td, th { padding: 0 }";
    let dump = dump(name, &format!("{page} {style}"), table);
    let mut pages: Vec<Vec<(i64, i64, String)>> = vec![];
    for rect in dump["paint"]["rects"].as_array().unwrap() {
        let [y, width, height] = ["y", "width", "height"].map(|key| rect[key].as_f64().unwrap());
        if height < 8.0 && width > 20.0 {
            let page = rect["page"].as_u64().unwrap() as usize;
            pages.resize(pages.len().max(page + 1), vec![]);
            pages[page].push(((y + height / 2.0).round() as i64, height.round() as i64, rect["color"].to_string()));
        }
    }
    for lines in &mut pages {
        lines.sort();
        lines.dedup();
    }
    pages.into_iter().map(|lines| lines.into_iter().map(|(_, height, color)| (height, color)).collect()).collect()
}

const RED_LINE: &str = "[255,0,0,255]";

fn body_rows(count: usize) -> String {
    (0..count).map(|row| format!("<tr><td>{row}</td><td>b</td></tr>")).collect()
}

/// A line at a page break belongs to the row that has the border: the last row of a page had none, because the row
/// behind it, on the next page, painted it there.
#[test]
fn the_rows_at_a_page_break_have_their_own_borders() {
    let red = |count: usize| vec![(2, RED_LINE.to_string()); count];
    let table = format!("<table>{}</table>", body_rows(9));
    // (rows of 18px: 6 are on a page of 120px)
    let of = |name: &str, style: &str| lines_of_the_pages(name, style, &table);
    assert_eq!(of("break_all", "td { border: 2px solid #f00 }"), [red(7), red(4)]);
    // of the 6 rows on the first page every one has a line below it, and there is none at the top of the next page
    assert_eq!(of("break_bottom", "td { border-bottom: 2px solid #f00 }"), [red(6), red(3)]);
    assert_eq!(of("break_top", "td { border-top: 2px solid #f00 }"), [red(6), red(3)]);
    assert_eq!(of("break_row", "tr { border-bottom: 2px solid #f00 }"), [red(6), red(3)]);
    // the border of the table is only at its start and at its end
    let blue = vec![(4, BLUE_LINE.to_string())];
    assert_eq!(of("break_table", "table { border: 4px solid #00f }"), [blue.clone(), blue]);
}

#[test]
fn a_row_group_has_its_border_where_it_ends_at_a_page_break() {
    let red = (2, RED_LINE.to_string());
    let blue = (4, BLUE_LINE.to_string());
    let style = "tbody { border: 4px solid #00f } td { border: 2px solid #f00 } .next { break-before: page }";
    let table = format!("<table><tbody>{}</tbody><tbody class=next>{}</tbody></table>", body_rows(2), body_rows(8));
    let pages = lines_of_the_pages("break_group", style, &table);
    assert_eq!(pages[0], [blue.clone(), red.clone(), blue.clone()]);
    // the second one starts on this page, and goes on on the next one
    assert_eq!((pages[1].first(), pages[1].last()), (Some(&blue), Some(&red)));
    assert_eq!((pages[2].first(), pages[2].last()), (Some(&red), Some(&blue)));
}

#[test]
fn a_cell_that_spans_rows_has_a_border_where_the_page_ends_below_it() {
    let table = format!(
        "<table><tr><td>1</td><td>b</td></tr><tr><td rowspan=2>2</td><td>b</td></tr><tr><td>b</td></tr>{}</table>",
        "<tr class=next><td>4</td><td>b</td></tr>"
    );
    let style = "td { border-bottom: 2px solid #f00 } td[rowspan] { border-bottom: 4px solid #00f } .next { break-before: page }";
    let pages = lines_of_the_pages("break_rowspan", style, &table);
    let (red, blue) = ((2, RED_LINE.to_string()), (4, BLUE_LINE.to_string()));
    // the lines below the two cells that end the page have the same middle
    assert_eq!(pages, [vec![red.clone(), red.clone(), red.clone(), blue], vec![red]]);
}

/// Next to a cell that spans rows and fills the page, the last row ends above the footer that is repeated: each of them has its own border.
#[test]
fn a_row_that_ends_above_a_repeated_footer_has_its_own_border() {
    let of = |name: &str, cell: &str| {
        let rows = body_rows(9).replacen("<tr><td>0</td>", &format!("<tr><td rowspan=9>{cell}</td>"), 1);
        let rows = (1..9).fold(rows, |rows, row| rows.replace(&format!("<td>{row}</td>"), ""));
        let table = format!("<table><tfoot><tr><td>f</td><td>f</td></tr></tfoot>{rows}</table>");
        let style = "tbody tr { height: 30px } tbody td { border-bottom: 2px solid #f00 } tfoot td { border-top: 4px solid #00f }";
        lines_of_the_pages(name, style, &table).swap_remove(0)
    };
    let (red, blue) = ((2, RED_LINE.to_string()), (4, BLUE_LINE.to_string()));
    // three rows of 30 pixels are on the page, and the footer directly behind them
    assert_eq!(of("break_beside_a_box", "x"), [red.clone(), red.clone(), blue.clone()]);
    // but the text goes on below them
    assert_eq!(of("break_beside_a_text", &"word<br>".repeat(18)), [red.clone(), red.clone(), red, blue]);
}

#[test]
fn a_row_that_is_cut_has_no_border_at_the_cut() {
    let table = format!("<table><tr><td>{}</td></tr></table>", "word ".repeat(200));
    let pages = lines_of_the_pages("break_cut", "td { border: 2px solid #f00 }", &table);
    assert!(pages.len() >= 3, "{pages:?}");
    assert_eq!(pages.iter().map(Vec::len).collect::<Vec<_>>(), [&[1][..], &vec![0; pages.len() - 2], &[1]].concat());
}

/// The last row of a page and the footer that is repeated behind it have one border together, also if there is room left
/// on the page.
#[test]
fn a_repeated_footer_shares_its_border_with_the_row_in_front_of_it() {
    let table = format!("<table><tfoot><tr><td>f</td><td>f</td></tr></tfoot>{}</table>", body_rows(12));
    let of = |name: &str, height: u32| {
        let style = format!(
            "@page {{ size: 200px {height}px }} tbody td {{ border-bottom: 2px solid #f00; height: 17px }}
             tfoot td {{ border-top: 4px solid #00f; border-bottom: 4px solid #00f; height: 16px }}"
        );
        lines_of_the_pages(name, &style, &table).swap_remove(0)
    };
    // the rows are 19px high (the first is 18px), and the footer needs 20px
    let red = |count: usize| vec![(2, RED_LINE.to_string()); count];
    let footer = vec![(4, BLUE_LINE.to_string()); 2];
    assert_eq!(of("break_footer_full", 115), [red(3), footer.clone()].concat());
    assert_eq!(of("break_footer_room_left", 125), [red(3), footer].concat());
}

/// The parts of the box of a table with a green background and a blue border of 4px: the page, the left, the top and the
/// height of the background, and the tops of the horizontal lines of the border.
fn table_boxes(name: &str, style: &str, body: &str) -> Vec<((u64, i64), (i64, i64), Vec<i64>)> {
    let page = "@page { size: 200px 140px; margin: 10px 0 } body { margin: 0; font: 10px/16px serif }
        table { width: 100%; border-spacing: 0; border: 4px solid #00f; background: #0f0 } td, th { padding: 0 }";
    let dump = dump(name, &format!("{page} {style}"), body);
    let rects = |color: &str| -> Vec<(u64, [i64; 4])> {
        let rects = dump["paint"]["rects"].as_array().unwrap().iter().filter(|rect| rect["color"].to_string() == color);
        rects
            .map(|rect| (rect["page"].as_u64().unwrap(), ["x", "y", "width", "height"].map(|key| rect[key].as_f64().unwrap().round() as i64)))
            .collect()
    };
    let lines = rects(BLUE_LINE);
    rects("[0,255,0,255]")
        .into_iter()
        .map(|(page, [x, y, width, height])| {
            let mut tops: Vec<i64> = lines
                .iter()
                .filter(|(of, line)| *of == page && line[0] == x && line[2] == width && line[3] == 4)
                .map(|(_, line)| line[1])
                .collect();
            tops.sort();
            ((page, x), (y, height), tops)
        })
        .collect()
}

/// With separate borders the border of a table is only where the table starts and ends, and not where a page cuts it. The
/// part on the last page is as high as its rows.
#[test]
fn a_table_has_no_border_of_its_own_at_a_page_break() {
    // rows of 16px on pages of 120px, from 10 to 130: 7 rows and 3
    let table = format!("<table>{}</table>", body_rows(10));
    assert_eq!(
        table_boxes("own_border", "", &table),
        [((0, 0), (10, 120), vec![10]), ((1, 0), (10, 3 * 16 + 4), vec![10 + 3 * 16])]
    );
    // three pages: the one in the middle has neither of them
    let table = format!("<table>{}</table>", body_rows(16));
    assert_eq!(
        table_boxes("own_border_middle", "", &table),
        [((0, 0), (10, 120), vec![10]), ((1, 0), (10, 120), vec![]), ((2, 0), (10, 2 * 16 + 4), vec![10 + 2 * 16])]
    );
}

#[test]
fn the_padding_of_a_table_is_not_repeated_at_a_page_break() {
    // 4 rows are on the first page, 5 on the second and one on the last, between the header and the footer
    let table = format!(
        "<table><thead><tr><th>h</th><th>h</th></tr></thead><tfoot><tr><td>f</td><td>f</td></tr></tfoot>{}</table>",
        body_rows(10)
    );
    assert_eq!(
        table_boxes("own_border_padding", "table { padding: 5px 0 }", &table),
        [((0, 0), (10, 120), vec![10]), ((1, 0), (10, 120), vec![]), ((2, 0), (10, 3 * 16 + 5 + 4), vec![10 + 3 * 16 + 5])]
    );
}

#[test]
fn a_table_in_columns_has_its_own_border_at_its_start_and_at_its_end() {
    let table = format!("<div style='columns: 2; column-gap: 0; column-fill: auto; height: 120px'><table>{}</table></div>", body_rows(10));
    assert_eq!(
        table_boxes("own_border_columns", "", &table),
        [((0, 0), (10, 120), vec![10]), ((0, 100), (10, 3 * 16 + 4), vec![10 + 3 * 16])]
    );
}

#[test]
fn the_background_of_a_table_is_behind_all_of_its_rows_on_the_last_page() {
    let table = format!("<table>{}</table>", body_rows(10));
    let boxes = table_boxes("collapsed_background", "table { border-collapse: collapse; border: none }", &table);
    assert_eq!(boxes, [((0, 0), (10, 120), vec![]), ((1, 0), (10, 3 * 16), vec![])]);
}
