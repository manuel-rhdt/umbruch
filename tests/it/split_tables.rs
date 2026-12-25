//! A table or a grid that is split over pages is laid out like one that is not split.

use crate::common;

use serde_json::Value;

/// The layout of a document, and what was logged.
fn dump(html: &str) -> (Value, String) {
    // (the tests run in parallel: each call has files of its own)
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = crate::common::tmp_dir(module_path!());
    let input = dir.join(format!("split_tables_{call}.html"));
    std::fs::write(&input, html).unwrap();
    let output = common::umbruch()
        .unwrap()
        .env("RUST_LOG", "warn")
        .args(["--no-system-fonts", "--dump-layout", "-"])
        .arg(&input)
        .arg(dir.join(format!("split_tables_{call}.pdf")))
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "{log}");
    (serde_json::from_slice(&output.stdout).unwrap(), log)
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Found {
    page: u64,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

/// Where the elements with a tag are, in the order of the document.
fn boxes(node: &Value, tag: &str) -> Vec<Found> {
    fn collect(node: &Value, tag: &str, found: &mut Vec<Found>) {
        if node["tag"] == tag && node["border_box"].is_object() {
            let number = |key: &str| node["border_box"][key].as_f64().unwrap();
            found.push(Found {
                page: node["page"].as_u64().unwrap(),
                x: number("x"),
                y: number("y"),
                width: number("width"),
                height: number("height"),
            });
        }
        for child in node["children"].as_array().into_iter().flatten() {
            collect(child, tag, found);
        }
    }
    let mut found = vec![];
    collect(node, tag, &mut found);
    found
}

/// The widths of the columns of a table are found when it is laid out for a page. They were the ones
/// of the page before where the pages are not equally wide.
#[test]
fn the_columns_have_the_widths_for_their_own_page() {
    let rows = "<tr><td>one</td><td>two</td><td>three</td></tr>".repeat(40);
    let tables = [
        format!("<table style='table-layout: fixed; width: 100%'>{rows}</table>"),
        format!("<table style='width: 100%'><col style='width: 20%'><col style='width: 50%'>{rows}</table>"),
    ];
    // the widths of the content of the first page, and of the ones on the left and on the right
    let pages = [("@page :first { size: 300px 300px }", [260.0, 560.0, 560.0]), ("@page :left { margin-left: 120px }", [560.0, 460.0, 560.0])];
    for table in &tables {
        for (rule, widths) in pages {
            let (layout, _) = dump(&format!(
                "<!DOCTYPE html><style>@page {{ size: 600px 300px; margin: 20px }} {rule} body {{ margin: 0 }}</style>\
                 <p>text</p>{table}"
            ));
            let cells = boxes(&layout["document"], "td");
            assert_eq!(cells.len(), 120);
            assert!(cells[119].page >= 3, "{:?}", cells[119]);
            for row in cells.chunks(3) {
                let width = if row[0].page == 0 { widths[0] } else { widths[2 - row[0].page as usize % 2] };
                // (the spacing of the borders is 2 pixels)
                let right = row[0].x - 2.0 + width - 2.0;
                assert!((row[2].x + row[2].width - right).abs() < 0.5, "{rule} {table:.50}: {row:?} ends at {right}");
            }
        }
    }
}
