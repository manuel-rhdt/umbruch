//! Standalone output, including Pandoc's `table { display: block }`. Regenerate with Pandoc 3.14:
//! `pandoc -s --math-method=mathml -M pagetitle=Tables tests/data/pandoc-tables.md -o tests/data/pandoc-tables.html`

use crate::common;
use serde_json::Value;
use std::sync::OnceLock;

fn dump() -> &'static Value {
    static DUMP: OnceLock<Value> = OnceLock::new();
    DUMP.get_or_init(|| {
        let output = common::umbruch()
            .unwrap()
            .args(["--dump-layout", "-", "tests/data/pandoc-tables.html"])
            .arg(common::tmp_dir(module_path!()).join("tables.pdf"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    })
}

fn boxes<'a>(node: &'a Value, tag: &str) -> Vec<&'a Value> {
    let mut found = Vec::new();
    if node["tag"] == tag && node["border_box"].is_object() {
        found.push(node);
    }
    if let Some(children) = node["children"].as_array() {
        for child in children {
            found.extend(boxes(child, tag));
        }
    }
    found
}

fn table(index: usize) -> &'static Value {
    boxes(&dump()["document"], "table")[index]
}

fn size(node: &Value, key: &str) -> f64 {
    node["border_box"][key].as_f64().unwrap()
}

#[test]
fn pipe_table_columns_follow_the_separator_widths() {
    for (index, shares) in [(1, [16., 54., 29.]), (2, [29., 54., 16.])] {
        let t = table(index);
        let headers = boxes(t, "th");
        assert_eq!(headers.len(), 3);
        for (cell, share) in headers.iter().zip(shares) {
            let expected = size(t, "width") * share / 99.;
            let actual = size(cell, "width");
            assert!(
                (actual - expected).abs() < 1.,
                "table {index}: {actual} instead of {expected}"
            );
        }
    }
}

fn painted(text: &str) -> Vec<&'static Value> {
    dump()["paint"]["text"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|run| run["pieces"][0]["text"] == text)
        .collect()
}

#[test]
fn unweighted_pipe_table_keeps_its_caption_and_alignment() {
    let t = table(0);
    let headers = boxes(t, "th");
    let caption = boxes(t, "caption")[0];
    assert!(size(caption, "y") + size(caption, "height") <= size(headers[0], "y"));
    let x = |text| painted(text)[0]["x"].as_f64().unwrap();
    assert!((x("Name") - x("Sample")).abs() < 1.);
    assert!(x("42") > x("Count") + 10.);
}

#[test]
fn grid_table_spans_both_rows_and_columns() {
    let cells = boxes(table(3), "td");
    assert_eq!(cells.len(), 7);
    assert!(
        (size(cells[0], "height") - size(cells[1], "height") - size(cells[3], "height")).abs() < 1.
    );
    assert!(
        (size(cells[5], "width") - size(cells[0], "width") - size(cells[1], "width")).abs() < 1.
    );
}

#[test]
fn multiline_table_wraps_inside_the_middle_column() {
    let t = table(4);
    let cells = boxes(t, "td");
    assert_eq!(cells.len(), 3);
    assert!(size(cells[1], "height") > size(boxes(t, "th")[1], "height"));
    assert!(size(cells[1], "width") > size(cells[0], "width"));
    assert!(size(cells[2], "x") + size(cells[2], "width") <= size(t, "x") + size(t, "width") + 1.);
}

#[test]
fn math_and_image_fit_inside_their_cells() {
    let cells = boxes(table(5), "td");
    assert_eq!(cells.len(), 2);
    for (cell, tag) in cells.iter().zip(["math", "img"]) {
        let item = boxes(cell, tag)[0];
        for (start, extent) in [("x", "width"), ("y", "height")] {
            assert!(size(item, extent) > 0.);
            assert!(size(item, start) >= size(cell, start));
            assert!(
                size(item, start) + size(item, extent)
                    <= size(cell, start) + size(cell, extent) + 1.
            );
        }
    }
}

#[test]
fn each_page_has_one_header_and_no_rows_are_lost_or_duplicated() {
    let headers = painted("Sequence");
    assert!(headers.len() > 1);
    let mut pages = std::collections::BTreeSet::new();
    for n in 1..=65 {
        let rows = painted(&format!("Row{n}"));
        assert_eq!(rows.len(), 1, "Row{n}");
        let row = rows[0];
        let page = row["page"].as_u64().unwrap();
        pages.insert(page);
        let header = headers.iter().find(|h| h["page"] == page).unwrap();
        assert!(header["y"].as_f64().unwrap() < row["y"].as_f64().unwrap());
    }
    assert_eq!(pages.len(), headers.len());
}
