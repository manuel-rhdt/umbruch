//! The captions of a table are above and below the box that has its border and its background
//! (CSS 2.2, 17.4), and they stay with the rows next to them at a page break; expressed against the
//! layout dump.

use crate::common;

use serde_json::Value;

/// A page of 220 x 160 pixels with a margin of 10: the content area is 200 pixels wide and 140
/// high. The captions have lines of 10 pixels, and the letters of them are 10 pixels wide.
const PAGE: &str = "@page{size:220px 160px;margin:10px}\
                    @font-face{font-family:Ahem;src:url(Ahem.ttf)}body{margin:0;font:10px/10px Ahem}\
                    table{border:5px solid #0f0;border-spacing:0;background:#00f}td,th{padding:0}\
                    caption{background:#f90}.w{width:100%}.b{caption-side:bottom}.r{height:20px;background:#f0f}";

const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const ORANGE: [u8; 3] = [255, 153, 0];
const PINK: [u8; 3] = [255, 0, 255];
const HEAD: [u8; 3] = [0, 255, 255];

const TOP: &str = "<caption>top</caption>";
const BOTTOM: &str = "<caption class=b>bottom</caption>";

/// The layout of a document, and what was logged.
fn run(name: &str, body: &str, arguments: &[&str]) -> (std::process::Output, std::path::PathBuf) {
    // (a directory for each test: they copy the font in parallel)
    let dir = common::tmp_dir(module_path!()).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::create_dir_all(common::pdf_dir()).unwrap();
    std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/wpt/fonts/Ahem.ttf"), dir.join("Ahem.ttf")).unwrap();
    let input = dir.join(format!("table_captions__{name}.html"));
    std::fs::write(&input, format!("<!doctype html><style>{PAGE}</style>{body}")).unwrap();
    let pdf = common::pdf_dir().join(format!("table_captions__{name}.pdf"));
    let output = common::umbruch().unwrap().args(arguments).arg(&input).arg(&pdf).output().unwrap();
    (output, pdf)
}

fn dump(name: &str, body: &str) -> Value {
    let (output, _) = run(name, body, &["--dump-layout", "-"]);
    let log = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{log}");
    // (the height of every page is the one that the paginator counted)
    assert!(!log.contains("counted"), "{log}");
    assert!(!log.contains("caption-side"), "{log}");
    serde_json::from_slice(&output.stdout).unwrap()
}

/// The boxes of a color, as `(page, x, y, width, height)`: the first page is 1.
fn painted(dump: &Value, color: [u8; 3]) -> Vec<(u64, i64, i64, i64, i64)> {
    let color = serde_json::json!([color[0], color[1], color[2], 255]);
    let rects = dump["paint"]["rects"].as_array().unwrap().iter().filter(|rect| rect["color"] == color);
    let get = |rect: &Value, key: &str| rect[key].as_f64().unwrap().round() as i64;
    rects.map(|r| (r["page"].as_u64().unwrap() + 1, get(r, "x"), get(r, "y"), get(r, "width"), get(r, "height"))).collect()
}

/// The pages and the vertical extents of the boxes of a color, from the first page to the last.
fn extents(dump: &Value, color: [u8; 3]) -> Vec<(u64, i64, i64)> {
    let mut extents: Vec<_> = painted(dump, color).into_iter().map(|(page, _, y, _, height)| (page, y, y + height)).collect();
    extents.sort();
    extents
}

fn rows(count: usize) -> String {
    "<tr><td><div class=r></div></td></tr>".repeat(count)
}

fn head(height: u32) -> String {
    format!("<thead><tr><th><div style='height:{height}px;background:#0ff'></div></th></tr></thead>")
}

fn lines(count: usize) -> String {
    format!("<div style='height:{}px'></div>", 10 * count)
}

/// The sizes that a browser has (`data-expected-*` and `data-offset-*`).
fn check(name: &str, body: &str) {
    let (output, _) = run(name, body, &["--check-layout"]);
    let log = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "{log}");
}

#[test]
fn the_border_and_the_background_of_a_table_are_around_its_rows() {
    let dump = dump("around", &format!("<table class=w>{TOP}{}{BOTTOM}</table>", rows(2)));
    assert_eq!(painted(&dump, ORANGE), [(1, 10, 10, 200, 10), (1, 10, 70, 200, 10)]);
    assert_eq!(extents(&dump, BLUE), [(1, 20, 70)]);
    assert_eq!(extents(&dump, PINK), [(1, 25, 45), (1, 45, 65)]);
    let border = painted(&dump, GREEN);
    assert_eq!(border.iter().map(|side| side.2).min(), Some(20));
    assert_eq!(border.iter().map(|side| side.2 + side.4).max(), Some(70));
}

#[test]
fn the_collapsed_borders_of_a_table_are_around_its_rows() {
    let style = "border-collapse:collapse;border:4px solid #0f0";
    let dump = dump("collapsed", &format!("<table class=w style='{style}'>{TOP}{}{BOTTOM}</table>", rows(2)));
    // (half of the border is in the cells, and the box of the table has the other half)
    assert_eq!(painted(&dump, ORANGE), [(1, 10, 10, 200, 10), (1, 10, 68, 200, 10)]);
    let border = painted(&dump, GREEN);
    assert_eq!(border.iter().map(|side| side.2).min(), Some(20));
    assert_eq!(border.iter().map(|side| side.2 + side.4).max(), Some(68));
}

#[test]
fn a_caption_makes_a_table_as_wide_as_its_longest_word() {
    let cell = "<tr><td><div style='width:50px;height:20px'></div></td></tr>";
    check(
        "width",
        &format!(
            "<table data-expected-width=60 data-expected-height=70><caption data-expected-width=60
               data-expected-height=40>aa bbb cccc dd eeee</caption>{cell}</table>
             <table data-expected-width=80><caption data-expected-width=80>aa bbbbbbbb</caption>{cell}</table>
             <table data-expected-width=130><caption style='width:100px;margin:0 15px'
               data-expected-width=100>a</caption>{cell}</table>"
        ),
    );
}

#[test]
fn the_height_of_a_table_is_the_one_of_the_box_around_its_rows() {
    let cell = "<tr><td><div style='width:50px;height:20px'></div></td></tr>";
    check(
        "height",
        &format!("<table style='height:80px' data-expected-height=100>{TOP}{cell}{BOTTOM}</table>
                  <div style='display:flex;height:120px'><table data-expected-height=120>{TOP}{cell}</table></div>"),
    );
    let dump = dump("height_painted", &format!("<table class=w style='height:80px'>{TOP}{}</table>", rows(1)));
    assert_eq!(extents(&dump, BLUE), [(1, 20, 100)]);
}

#[test]
fn a_table_item_adds_its_caption_to_its_height_or_column_flex_basis() {
    for (name, container, size) in [
        ("row", "display:flex;align-items:start", "height:90px"),
        ("column", "display:flex;flex-direction:column", "height:40px;flex:0 0 90px"),
        ("grid", "display:grid", "height:90px"),
    ] {
        check(
            name,
            &format!(
                "<div style='{container}' data-expected-height=100>
                   <table style='border:0;{size}' data-expected-height=100>{TOP}
                     <tr><td data-expected-height=90>x</td></tr>
                   </table>
                 </div>"
            ),
        );
    }
}

#[test]
fn the_bottom_of_a_positioned_table_includes_its_caption() {
    let table = format!("<table class=w style='position:absolute;bottom:0;height:90px'>{TOP}{}</table>", rows(1));
    let dump = dump("absolute", &format!("<div style='position:relative;height:120px'>{table}</div>"));
    assert_eq!(extents(&dump, ORANGE), [(1, 30, 40)]);
    assert_eq!(extents(&dump, BLUE), [(1, 40, 130)]);
}

#[test]
fn only_an_auto_height_stretches_to_the_height_of_the_container() {
    for display in ["flex", "grid"] {
        for (name, size, height) in [
            ("auto", "", 120),
            ("given", "height:90px", 100),
            ("percent", "height:50%", 70),
            ("limited", "height:90px;max-height:60px", 70),
        ] {
            check(
                &format!("{display}_{name}"),
                &format!(
                    "<div style='display:{display};height:120px'>
                       <table style='{size}' data-expected-height={height}>{TOP}{}</table>
                     </div>",
                    rows(1)
                ),
            );
        }
    }
}

#[test]
fn a_table_with_a_height_starts_at_the_bottom_of_a_reversed_flex_line() {
    check(
        "wrap_reverse",
        &format!(
            "<div style='display:flex;flex-wrap:wrap-reverse;height:120px'>
               <table style='width:80px;height:90px' data-offset-y=30>{}</table>
             </div>",
            rows(1)
        ),
    );
}

#[test]
fn a_positioned_table_with_a_height_does_not_stretch_between_its_insets() {
    check(
        "absolute_stretch",
        &format!(
            "<div style='position:relative;height:120px'>
               <table style='position:absolute;inset:0;align-self:stretch;height:90px' data-expected-height=90>{}</table>
             </div>",
            rows(1)
        ),
    );
}

#[test]
fn the_height_of_a_table_can_give_it_a_width_through_its_aspect_ratio() {
    for (name, size, width) in [
        ("ratio", "height:100px", 100),
        ("ratio_limited", "height:100px;max-height:60px", 60),
        ("ratio_percent", "height:50%", 60),
    ] {
        check(
            name,
            &format!(
                "<div style='height:120px'>
                   <table style='border:0;{size};aspect-ratio:1' data-expected-width={width}>
                     <tr><td>aaaa aaaa aaaa</td></tr>
                   </table>
                 </div>"
            ),
        );
    }
}

#[test]
fn a_stretched_maximum_height_leaves_room_for_the_margins_and_caption() {
    for (name, size) in [("stretch_height", "height:240px"), ("stretch_basis", "flex-basis:240px")] {
        check(
            name,
            &format!(
                "<div style='display:flex;flex-direction:column;height:120px'>
                   <table style='border:0;{size};flex-shrink:0;max-height:stretch;margin:10px' data-expected-height=100>
                     {TOP}{}
                   </table>
                   <div data-offset-y=120></div>
                 </div>",
                rows(1)
            ),
        );
    }
}

#[test]
fn a_flex_item_with_a_ratio_uses_the_width_of_its_flex_container() {
    for (name, direction, size, width, height) in [
        ("ratio_padding", "row", "height:100px;box-sizing:content-box;padding:0 10%", 140, 100),
        ("ratio_stretch", "column", "height:50%;max-height:min-content", 200, 60),
    ] {
        check(
            name,
            &format!(
                "<div style='display:flex;flex-direction:{direction};height:120px'>
                   <table style='border:0;aspect-ratio:1;{size}' data-expected-width={width} data-expected-height={height}>
                     {}
                   </table>
                 </div>",
                rows(1)
            ),
        );
    }
}

#[test]
fn a_vertical_table_uses_the_basis_in_the_direction_of_the_flex_column() {
    check(
        "vertical",
        "<div style='display:flex;flex-direction:column;height:120px;align-items:start'>
           <table style='border:0;writing-mode:vertical-rl;flex:0 0 90px' data-expected-width=20 data-expected-height=90>
             <tr><td><div style='height:20px;width:20px'></div></td></tr>
           </table>
         </div>",
    );
}

#[test]
fn a_flexible_table_measures_the_rows_in_the_width_between_its_margins() {
    check(
        "margin",
        "<div style='display:flex;flex-direction:column;height:120px'>
           <table style='border:0;flex:1;max-height:30px;margin:0 50px' data-expected-width=100 data-expected-height=40>
             <tr><td style='line-height:20px'>aaaa aaaa aaaa</td></tr>
           </table>
           <div style='height:10px' data-offset-y=40></div>
         </div>",
    );
}

#[test]
fn a_table_can_grow_and_shrink_in_a_flex_column() {
    for (name, size, height) in [
        ("basis", "flex-basis:50%", 70),
        ("cap", "height:90px;max-height:50%", 60),
        ("grow", "flex:1 0 80px", 120),
        ("grow_limited", "flex:1 0 40px;max-height:60px", 60),
        ("shrink", "height:180px", 120),
    ] {
        check(
            name,
            &format!(
                "<div style='display:flex;flex-direction:column;height:120px'>
                   <table style='{size}' data-expected-height={height}>{TOP}{}</table>
                 </div>",
                rows(1)
            ),
        );
    }
}

#[test]
fn a_flex_column_limits_the_basis_of_a_table_without_captions_but_not_its_rows() {
    for (count, height) in [(1, 60), (5, 100)] {
        check(
            &format!("basis_without_caption_{count}"),
            &format!(
                "<div style='display:flex;flex-direction:column;height:120px'>
                   <table style='border:0;height:40px;flex:0 0 90px;max-height:60px' data-expected-height={height}>{}</table>
                 </div>",
                rows(count)
            ),
        );
    }
}

#[test]
fn the_percentage_basis_of_a_table_is_of_the_content_height_of_its_flex_column() {
    check(
        "nested",
        &format!(
            "<div style='height:120px'>
               <div style='display:flex;flex-direction:column;height:100%;padding:10px 0;box-sizing:border-box'>
                 <table style='flex:0 0 90%' data-expected-height=100>{TOP}{}</table>
               </div>
             </div>",
            rows(1)
        ),
    );
}

#[test]
fn the_content_of_a_table_can_set_its_flex_basis_or_limit_its_height() {
    for (name, size) in [
        ("content", "flex-basis:content"),
        ("min_content", "flex-basis:min-content"),
        ("max_content", "flex-basis:max-content"),
        ("max_height", "max-height:min-content"),
    ] {
        check(
            name,
            &format!(
                "<div style='display:flex;flex-direction:column'>
                   <table style='border:0;height:90px;{size}' data-expected-height=20>{}</table>
                 </div>",
                rows(1)
            ),
        );
    }
}

#[test]
fn a_table_at_either_end_of_a_flex_column_keeps_its_minimum_height() {
    let row = rows(1);
    let dump = dump(
        "minimum",
        &format!(
            "<style>table{{border:0;min-height:60px}}</style>
             <div style='display:flex;flex-direction:column'>
               <table>{row}</table><div style='height:10px'></div><table>{TOP}{row}</table>
             </div>"
        ),
    );
    // The minimum of the last item includes the caption.
    assert_eq!(extents(&dump, ORANGE), [(1, 80, 90)]);
    assert_eq!(extents(&dump, BLUE), [(1, 10, 70), (1, 90, 140)]);
}

#[test]
fn a_table_percentage_needs_a_definite_height_of_the_flex_column() {
    for (name, column, size) in [
        ("auto_column", "", "height:100%"),
        ("auto_basis", "", "flex-basis:50%"),
        ("minimum_column", "min-height:120px", "height:50%"),
        ("absolute_column", "position:absolute;width:100%", "height:100%"),
    ] {
        check(
            name,
            &format!(
                "<div style='display:flex;flex-direction:column;{column}'>
                   <table style='border:0;{size}' data-expected-height=20>{}</table>
                   <div style='height:60px' data-offset-y=20></div>
                 </div><div style='height:10px'></div>",
                rows(1)
            ),
        );
    }
}

#[test]
fn the_min_content_height_of_a_flex_column_includes_the_height_of_its_table() {
    let dump = dump(
        "min_content_column",
        &format!(
            "<div style='display:grid;grid-template-rows:min-content'>
               <div style='display:flex;flex-direction:column'>
                 <table style='border:0;height:90px'>{}</table>
               </div>
             </div><div style='height:10px;background:#0ff'></div>",
            rows(1)
        ),
    );
    assert_eq!(extents(&dump, BLUE), [(1, 10, 100)]);
    assert_eq!(extents(&dump, HEAD), [(1, 100, 110)]);
}

#[test]
fn a_table_keeps_its_percentage_height_in_a_grid_that_is_split_over_pages() {
    let beside = "<div style='height:30px;background:#0ff'></div>".repeat(10);
    for (name, height, row, bottom) in [
        ("split_fixed", "300px", 75, 160),
        ("split_percent", "100%", 75, 160),
        ("split_fraction", "75%", 56, 123),
    ] {
        let dump = dump(
            name,
            &format!(
                "<style>@page{{size:220px 200px}}</style>
                 <div style='display:grid;grid-template-columns:1fr 1fr'>
                   <div>{beside}</div><table class=w style='border:0;height:{height}'>{}</table>
                 </div>",
                rows(2)
            ),
        );
        // The background fills the rest of the first page, and each row is on its own page.
        assert_eq!(extents(&dump, HEAD).last(), Some(&(2, 100, 130)));
        assert_eq!(extents(&dump, PINK), [(1, row, row + 20), (2, row, row + 20)]);
        assert_eq!(extents(&dump, BLUE), [(1, 10, 190), (2, 10, bottom)]);
    }
}

#[test]
fn tables_with_captions_and_a_zero_flex_basis_share_the_column_equally() {
    let dump = dump(
        "equal",
        &format!(
            "<style>@page{{size:220px 340px}}table{{border:0;flex:1 1 0}}</style>
             <div style='display:flex;flex-direction:column;height:300px'>
               <table>{TOP}{}</table><table>{TOP}{}</table>
             </div>",
            rows(1),
            rows(5)
        ),
    );
    assert_eq!(extents(&dump, ORANGE), [(1, 10, 20), (1, 160, 170)]);
    assert_eq!(extents(&dump, BLUE), [(1, 20, 160), (1, 170, 310)]);
}

#[test]
fn the_rows_of_a_split_table_share_its_minimum_height() {
    for (name, container) in [
        ("share_block", ""),
        ("share_column", "display:flex;flex-direction:column"),
        ("share_grid", "display:grid"),
    ] {
        let dump = dump(
            name,
            &format!(
                "<div style='height:50px'></div>
                 <div style='{container}'><table class=w style='border:0;min-height:200px'>{}</table></div>
                 <div style='height:10px;background:#0ff'></div>",
                rows(2)
            ),
        );
        // (each row is 100 pixels high, and the background fills the rest of the first page)
        assert_eq!(extents(&dump, BLUE), [(2, 10, 150), (3, 10, 110)]);
        assert_eq!(extents(&dump, HEAD), [(3, 110, 120)]);
    }
}

#[test]
fn a_maximum_height_of_the_content_does_not_limit_a_table_outside_of_a_flex_column() {
    for (name, container) in [("max_block", ""), ("max_row", "display:flex;align-items:start"), ("max_grid", "display:grid")] {
        check(
            name,
            &format!(
                "<div style='{container}'>
                   <table style='border:0;height:90px;max-height:min-content' data-expected-height=90>{}</table>
                 </div>",
                rows(1)
            ),
        );
    }
}

#[test]
fn the_minimum_height_of_a_table_is_not_repeated_on_each_page() {
    for (name, container) in [("split_column", "display:flex;flex-direction:column"), ("split_grid", "display:grid")] {
        let dump = dump(
            name,
            &format!(
                "<div style='{container}'>
                   <table class=w style='border:0;height:50px;min-height:100px'>{}</table>
                   <div style='height:20px;background:#0ff'></div>
                 </div>",
                rows(8)
            ),
        );
        assert_eq!(extents(&dump, BLUE), [(1, 10, 150), (2, 10, 30)]);
        assert_eq!(extents(&dump, HEAD), [(2, 30, 50)]);
    }
}

#[test]
fn a_short_table_grows_to_fit_its_rows_before_what_follows() {
    for (name, layout) in [("auto_widths", "auto"), ("fixed_widths", "fixed")] {
        let table = format!("<table class=w style='height:50px;border:0;table-layout:{layout}'>{}</table>", rows(5));
        let dump = dump(name, &format!("{table}<div class=r></div>"));
        assert_eq!(extents(&dump, BLUE), [(1, 10, 110)]);
        assert_eq!(extents(&dump, PINK).last(), Some(&(1, 110, 130)));
    }
}

#[test]
fn a_short_table_breaks_between_rows_like_one_with_auto_height() {
    let body = |size: &str| format!("<table class=w style='{size}'>{TOP}{}{BOTTOM}</table><div class=r></div>", rows(8));
    let auto = dump("split_auto", &body(""));
    let short = dump("split_short", &body("height:50px"));
    assert_eq!(extents(&short, BLUE).len(), 2);
    for color in [BLUE, GREEN, PINK, ORANGE] {
        assert_eq!(painted(&short, color), painted(&auto, color));
    }
}

#[test]
fn a_caption_is_at_the_side_of_a_right_to_left_table_that_its_margins_say() {
    let caption = "<caption style='width:60px;margin-right:10px'>a</caption>";
    let dump = dump("rtl", &format!("<div dir=rtl><table style='width:100px'>{caption}{}</table></div>", rows(1)));
    assert_eq!(painted(&dump, ORANGE), [(1, 140, 10, 60, 10)]);
    assert_eq!(painted(&dump, BLUE), [(1, 110, 20, 100, 30)]);
}

#[test]
fn a_caption_stays_with_the_row_behind_it() {
    // (the caption fits on the page, but not the first row)
    let dump = dump("keep_top", &format!("{}<table class=w>{TOP}{}</table>", lines(11), rows(2)));
    assert_eq!(extents(&dump, ORANGE), [(2, 10, 20)]);
    assert_eq!(extents(&dump, BLUE), [(2, 20, 70)]);
}

#[test]
fn a_caption_stays_with_the_row_in_front_of_it() {
    // (all rows fit on the page, but not the caption)
    let dump = dump("keep_bottom", &format!("{}<table class=w>{}{BOTTOM}</table>", lines(3), rows(5)));
    assert_eq!(extents(&dump, PINK).iter().map(|row| row.0).collect::<Vec<_>>(), [1, 1, 1, 1, 2]);
    assert_eq!(extents(&dump, ORANGE), [(2, 35, 45)]);
    assert_eq!(extents(&dump, BLUE), [(1, 40, 150), (2, 10, 35)]);
}

#[test]
fn a_repeated_header_and_footer_are_in_the_box_between_the_captions() {
    let foot = "<tfoot><tr><td><div style='height:10px;background:#0f8'></div></td></tr></tfoot>";
    let table = format!("<table class=w>{TOP}{}{}{foot}{BOTTOM}</table>", head(10), rows(9));
    let dump = dump("repeated", &table);
    assert_eq!(extents(&dump, HEAD), [(1, 25, 35), (2, 10, 20)]);
    assert_eq!(extents(&dump, [0, 255, 136]), [(1, 135, 145), (2, 100, 110)]);
    assert_eq!(extents(&dump, ORANGE), [(1, 10, 20), (2, 115, 125)]);
    assert_eq!(extents(&dump, BLUE), [(1, 20, 150), (2, 10, 115)]);
    assert_eq!(extents(&dump, PINK).len(), 9);
}

#[test]
fn a_page_with_a_caption_only_has_no_header_and_no_border() {
    let bottom = "<caption class=b style='break-before:page;margin-top:6px'>bottom</caption>";
    let dump = dump("caption_only", &format!("<table class=w>{}{}{bottom}</table>after", head(10), rows(2)));
    assert_eq!(extents(&dump, HEAD), [(1, 15, 25)]);
    // the box around the rows is whole on its page
    assert_eq!(extents(&dump, BLUE), [(1, 10, 70)]);
    assert!(painted(&dump, GREEN).iter().all(|side| side.0 == 1));
    // (the margin behind a forced break is kept)
    assert_eq!(extents(&dump, ORANGE), [(2, 16, 26)]);
}

#[test]
fn the_box_around_the_rows_starts_behind_a_forced_break() {
    let rows = format!("<tbody style='break-before:page'>{}</tbody>", rows(2));
    let dump = dump("forced", &format!("<table class=w><caption style='margin-bottom:6px'>top</caption>{rows}</table>"));
    assert_eq!(extents(&dump, ORANGE), [(1, 10, 20)]);
    assert_eq!(extents(&dump, BLUE), [(2, 10, 60)]);
    assert!(painted(&dump, GREEN).iter().all(|side| side.0 == 2));
}

#[test]
fn a_table_in_columns_has_its_captions_at_its_start_and_at_its_end() {
    let table = format!("<table class=w>{TOP}{}{BOTTOM}</table>", rows(8));
    let dump = dump("columns", &format!("<div style='columns:2;column-gap:0;column-fill:auto;height:140px'>{table}</div>"));
    assert_eq!(painted(&dump, ORANGE), [(1, 10, 10, 100, 10), (1, 110, 55, 100, 10)]);
    assert_eq!(painted(&dump, BLUE), [(1, 10, 20, 100, 130), (1, 110, 10, 100, 45)]);
}

#[test]
fn a_table_that_has_captions_only_has_its_border() {
    let dump = dump("no_rows", &format!("<table class=w>{TOP}{BOTTOM}</table>"));
    assert_eq!(extents(&dump, ORANGE), [(1, 10, 20), (1, 30, 40)]);
    assert_eq!(extents(&dump, BLUE), [(1, 20, 30)]);
}

#[test]
fn a_positioned_box_is_placed_in_the_table_with_its_captions() {
    let mark = "<i style='position:absolute;right:0;bottom:0;width:4px;height:4px;background:#0ff'></i>";
    let cell = format!("<tr><td>{mark}<div class=r></div></td></tr>");
    let dump = dump("positioned", &format!("<table class=w style='position:relative'>{TOP}{cell}{BOTTOM}</table>"));
    // (the table is 50 pixels high, from 10 to 60, and its border is 5 wide)
    assert_eq!(painted(&dump, HEAD), [(1, 201, 51, 4, 4)]);
}

#[test]
fn a_link_to_a_table_goes_to_its_caption() {
    let body = format!("<a href='#t'>a</a><table id=t class=w>{TOP}{}</table>", rows(1));
    let (output, pdf) = run("link", &body, &["--no-compression"]);
    assert!(output.status.success());
    let pdf = String::from_utf8_lossy(&std::fs::read(pdf).unwrap()).into_owned();
    // (20 of 160 pixels below the top of the page, in points from its bottom)
    assert!(pdf.contains("/XYZ 7.5 105 null"), "{:?}", pdf.lines().filter(|line| line.contains("/XYZ")).collect::<Vec<_>>());
}
