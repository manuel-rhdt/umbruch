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

/// Asserts that the cells of a table that is split over pages are as large, and as far to the right, as
/// the ones of the table on one page, and that the pages have what the paginator counted.
fn assert_split_like_whole((width, height): (u32, u32), rules: &str, body: &str) {
    let layout = |height: u32| {
        dump(&format!(
            "<!DOCTYPE html><style>@page {{ size: {width}px {height}px; margin: 30px }} body {{ margin: 0 }} {rules}</style>{body}"
        ))
    };
    let (split, log) = layout(height);
    assert!(!log.contains("the paginator counted"), "{log}");
    let (whole, _) = layout(6000);
    let cells = |layout: &Value| {
        let cells = boxes(&layout["document"], "td");
        (cells.last().unwrap().page, cells.iter().map(|cell| [cell.x, cell.width, cell.height]).collect::<Vec<_>>())
    };
    let ((last_page, split), (one_page, whole)) = (cells(&split), cells(&whole));
    assert!(last_page > 0 && one_page == 0);
    for (index, (split, whole)) in split.iter().zip(&whole).enumerate() {
        assert!(split.iter().zip(whole).all(|(a, b)| (a - b).abs() < 0.02), "cell {index}: {split:?} instead of {whole:?}");
    }
}

/// In a document with floats, a table with a table in a cell was laid out for every page from the widths
/// that the page before had left, and its first column got wider from page to page.
#[test]
fn a_table_in_a_cell_is_as_wide_on_every_page() {
    let inner = "<table style='table-layout: fixed; width: 100%'><tr><th>delta</th></tr></table>";
    let row = "<tr><td>gamma beta theta epsilon iota gamma m</td><td><div style='float: right'></div>iota gam</td></tr>";
    assert_split_like_whole((388, 200), "", &format!("<table><tr><td>{inner}</td></tr>{}</table>", row.repeat(24)));
}

/// A cell with a float in it was higher on the page that the table continues on.
#[test]
fn a_cell_with_a_float_is_as_high_as_without_the_pages() {
    let float = "<div style='float: right; width: 40px; border: 1px solid'></div>";
    let body = format!(
        "<div style='float: right'><table style='width: 240px'>\
         <thead><tr><th>epsilon</th><th>epsilon</th><th>delta epsilon omicron</th></tr></thead>\
         <tr><td>mu zeta nu epsilon lambda epsilon nu alpha beta zeta kappa mu</td></tr>\
         <tr><td></td><td>{float}epsilon omicron xi theta gamma gamma</td></tr></table></div><p>gamma eta</p>"
    );
    assert_split_like_whole((400, 460), "td, th { border: 1px solid }", &body);
}

/// What is behind a table or a grid on the page that it ends on is below the part of it on the page, not
/// below the whole of it, on every page that has a part.
#[test]
fn the_text_behind_a_split_table_is_below_its_last_part() {
    let rows = |tag: &str, count: usize| (0..count).map(|row| format!("<{tag}>row {row}</{tag}>")).collect::<String>();
    let table = |style: &str, count: usize| {
        let rows = (0..count).map(|row| format!("<tr><td>row {row}</td><td>cell</td></tr>")).collect::<String>();
        format!("<table style='{style}'><thead><tr><th>a</th><th>b</th></tr></thead>{rows}</table>")
    };
    let grid = format!("<div style='display: grid; grid-template-columns: 1fr 1fr'>{}</div>", rows("section", 90));
    let positioned = table("position: relative", 40).replacen("row 0", "row 0<i style='position: absolute; top: 1px; right: 0'>i</i>", 1);
    let float = "<div style='float: left; width: 50px'>float</div><p>beside the float</p>";
    for (name, content, tag) in [
        ("table", table("", 40), "td"),
        ("collapsed", table("border-collapse: collapse", 40), "td"),
        ("from right to left", table("direction: rtl; width: 100%", 40), "td"),
        ("grid", grid.clone(), "section"),
        ("positioned", positioned, "td"),
        ("with a float before it", format!("{float}{}", table("", 40)), "td"),
        ("grid with a float before it", format!("{float}{grid}"), "section"),
    ] {
        let (layout, log) = dump(&format!(
            "<!DOCTYPE html><style>@page {{ size: 400px 300px; margin: 30px }} body {{ margin: 0 }} h2 {{ margin: 10px 0 }}</style>\
             <p>text</p>{content}<h2>behind</h2><p>text</p>"
        ));
        assert!(!log.contains("the paginator counted"), "{name}: {log}");
        let (cells, behind) = (boxes(&layout["document"], tag), boxes(&layout["document"], "h2"));
        let last = cells.last().unwrap();
        assert!(last.page >= 2, "{name}: {last:?}");
        if behind[0].page == last.page {
            let gap = behind[0].y - last.y - last.height;
            assert!((9.0..=13.0).contains(&gap), "{name}: {gap} between {last:?} and {:?}", behind[0]);
        }
    }
}

/// The items of a split flex container are also laid out as high as their content is, to find its cuts. A
/// box at the bottom of an item stays at the bottom of the item as the container stretches it.
#[test]
fn a_positioned_box_stays_at_the_bottom_of_a_stretched_item() {
    // (the last page has room for what is behind the container)
    let text = "line of the text here ".repeat(92);
    for style in ["display: flex", "display: grid; grid-template-columns: 200px 100px"] {
        let (layout, _) = dump(&format!(
            "<!DOCTYPE html><style>@page {{ size: 400px 400px; margin: 20px }} body, h2, p {{ margin: 0 }}</style>\
             <div style='{style}'><div style='width: 200px'><p>{text}</p></div>\
             <div style='display: flex; position: relative; width: 100px'><b>x</b>\
             <i style='position: absolute; bottom: 0; right: 0'>mark</i></div></div><h2>behind</h2>"
        ));
        let (mark, behind) = (boxes(&layout["document"], "i")[0], boxes(&layout["document"], "h2")[0]);
        assert!(behind.page >= 1, "{behind:?}");
        assert_eq!(mark.page, behind.page, "{style}: {mark:?}, {behind:?}");
        assert!((mark.y + mark.height - behind.y).abs() < 1.0, "{style}: {mark:?}, {behind:?}");
    }
}
