//! Flex and grid containers with items that are beside each other: the items are parallel flows, each of which is split
//! on its own (see `docs/pagination.md`, "Grids that are split").

use crate::painted_words::{PAGE, Word, lines, on_page, print, word, words};

const ROW: &str = "display:flex";
const GRID: &str = "display:grid;grid-template-columns:1fr 1fr";

/// The page of a word, and the line that it is in there.
fn line(word: Word) -> (u64, f64) {
    (word.page, (word.y - 28.0) / 16.0)
}

fn boxes(printed: &crate::painted_words::Printed, color: [u8; 3]) -> Vec<(u64, f64, f64)> {
    printed.rects(color).iter().map(|&(page, _, y, _, height)| (page, y, height)).collect()
}

#[test]
fn every_item_fills_the_page_and_what_is_below_waits_for_all_of_them() {
    for (name, style) in [("flex", ROW), ("grid", GRID)] {
        let body = format!("<div style='{style}'><div>{}</div><div>{}</div></div><p>{}</p>", lines(0..14), lines(14..37), word(37));
        let found = print(&format!("lanes_{name}"), PAGE, &body).words(38);
        assert_eq!(on_page(&found, 0), (0..10).chain(14..24).collect::<Vec<_>>(), "{name}");
        assert_eq!(on_page(&found, 1), (10..14).chain(24..34).collect::<Vec<_>>(), "{name}");
        assert_eq!([line(found[10]), line(found[24]), line(found[37])], [(1, 0.0), (1, 0.0), (2, 3.0)], "{name}");
    }
}

#[test]
fn every_item_has_its_own_orphans_and_widows() {
    // (the paragraphs beside each other have 11 and 13 lines: only the first one leaves a line for the next page)
    let body = format!("<div style='{ROW}'><p>{}</p><p>{}</p></div>", lines(0..11), lines(11..24));
    let found = print("widows", PAGE, &body).words(24);
    assert_eq!(on_page(&found, 0), (0..9).chain(11..21).collect::<Vec<_>>());
}

#[test]
fn a_forced_break_ends_the_page_only_for_its_item() {
    let item = format!("<div><p>{}</p><p style='break-before:page'>{}</p></div>", lines(0..3), lines(3..5));
    let body = format!("<div style='{ROW}'>{item}<div>{}</div></div>", lines(5..20));
    let found = print("forced", PAGE, &body).words(20);
    assert_eq!(on_page(&found, 0), (0..3).chain(5..15).collect::<Vec<_>>());
    assert_eq!(line(found[3]), (1, 0.0));
}

#[test]
fn a_line_that_is_at_most_half_as_high_as_the_page_is_not_split() {
    // 7 lines leave room for 3, and the items have 5 and 6 lines
    for (count, first) in [(5, 7), (6, 10)] {
        let body = format!("<p>{}</p><div style='{ROW}'><p style='orphans:1;widows:1'>{}</p></div>", lines(0..7), lines(7..7 + count));
        assert_eq!(on_page(&print("small", PAGE, &body).words(7 + count), 0).len(), first, "{count}");
    }
}

#[test]
fn a_table_in_an_item_is_split_between_its_rows() {
    // (#416. The rows are higher than their `height`, which the paginator has to know: 9 of them are 162 pixels.)
    let table = |first: usize, count: usize| {
        let rows: String = (first..first + count).map(|number| format!("<tr><td>{}</td></tr>", word(number))).collect();
        format!("<table><thead><tr><th style='background:#0f0'>H</th></tr></thead>{rows}</table>")
    };
    let style = format!("{PAGE}tr{{height:16px}}td,th{{padding:1px 0}}");
    for (name, body, count) in [
        ("item", format!("<div style='{ROW}'>{}</div>", table(0, 20)), 20),
        ("in_item", format!("<div style='{GRID}'><div>{}</div><p>{}</p></div>", table(0, 20), word(20)), 21),
    ] {
        let printed = print(&format!("table_{name}"), &style, &body);
        let found = printed.words(count);
        let rows: Vec<u64> = found[..20].iter().map(|word| word.page).collect();
        assert_eq!(rows, [[0; 7], [1; 7]].concat().into_iter().chain([2; 6]).collect::<Vec<_>>(), "{name}");
        assert_eq!(boxes(&printed, [0, 255, 0]), [(0, 20.0, 18.0), (1, 20.0, 18.0), (2, 20.0, 18.0)], "{name}");
    }
}

#[test]
fn a_container_in_an_item_is_split() {
    // (the items of the inner container behind the first page were lost: #416)
    let kids: String = (0..8).map(|index| format!("<p>{}</p>", lines(3 * index..3 * index + 3))).collect();
    for (name, inner) in [
        ("stack", "display:flex;flex-direction:column".to_string()),
        ("grid", "display:grid;grid-template-columns:40px 40px".to_string()),
        ("columns", "columns:2;column-gap:0".to_string()),
    ] {
        let more: String = if name == "stack" { String::new() } else { (8..16).map(|index| format!("<p>{}</p>", lines(3 * index..3 * index + 3))).collect() };
        let count = if name == "stack" { 24 } else { 48 };
        let body = format!("<div style='{ROW};gap:10px'><div style='{inner}'>{kids}{more}</div><p>{}</p></div>", lines(count..count + 12));
        let found = print(&format!("nested_{name}"), PAGE, &body).words(count + 12);
        assert_eq!(found[..count].iter().map(|word| word.page).max(), Some(2), "{name}");
        assert_eq!(found[count + 11].page, 1, "{name}");
    }
}

#[test]
fn an_item_that_spans_lines_is_beside_all_of_them() {
    let side = format!("<div style='grid-row:span 3'>{}</div>", lines(0..25));
    let body = format!("<div style='{GRID}'>{side}<p>{}</p><p>{}</p><p>{}</p></div>", lines(25..31), lines(31..37), lines(37..43));
    let found = print("spanning", PAGE, &body).words(43);
    assert_eq!([found[9].page, found[10].page, found[24].page], [0, 1, 2]);
    // (the lines beside it are as high as they need to be, and share the rest of the height between them)
    let pages: Vec<u64> = found[25..].iter().map(|word| word.page).collect();
    assert!(pages.is_sorted() && pages[0] == 0 && pages[17] == 2, "{pages:?}");
}

#[test]
fn an_item_that_is_aligned_to_the_end_is_not_below_the_end_of_its_lines() {
    // (the lines beside it end higher than the layout of the container as a whole has them, and the item was lost)
    let nested = format!("<div style='padding:8px'><div style='padding:8px'><div style='{ROW}'><p>{}</p></div></div></div>", lines(26..42));
    let kids = format!("<div style='grid-row:span 2'>{}</div><div style='margin:12px 0'>{}</div>{nested}", word(42), lines(0..26));
    for (name, around) in [("page", ""), ("columns", "columns:2;column-fill:auto;column-gap:0")] {
        let body = format!("<div style='{around}'><div style='{GRID};gap:12px;align-items:end'>{kids}</div></div>");
        let found = print(&format!("aligned_{name}"), PAGE, &body).words(43);
        assert_eq!(found[42].page, found[41].page, "{name}");
        assert!(found[42].y <= found[41].y + 17.0, "{name}: {:?}", &found[40..]);
    }
    // the margin of 4 lines is not at the top of the second page, so the line ends there behind 2 lines
    let text = format!("<div><p>{}</p><p style='margin-top:64px'>{}</p></div>", lines(0..10), lines(10..12));
    let body = format!("<div style='{ROW}'>{text}<p style='align-self:flex-end'>{}</p></div>", word(12));
    assert_eq!(line(print("aligned_margin", PAGE, &body).words(13)[12]), (1, 1.0));
}

#[test]
fn the_boxes_of_the_items_are_as_high_as_their_line_on_every_page() {
    let body = format!(
        "<div style='{ROW}'><div style='background:#0f0;border:4px solid #00f;border-width:4px 0'>{}</div><div>{}</div></div>",
        lines(0..2),
        lines(2..27)
    );
    let printed = print("stretched", PAGE, &body);
    printed.words(27);
    // (`box-decoration-break: slice`)
    let green = boxes(&printed, [0, 255, 0]);
    assert_eq!(green, [(0, 20.0, 160.0), (1, 20.0, 160.0), (2, 20.0, 80.0)]);
    let edges: Vec<(u64, f64)> = printed.rects([0, 0, 255]).iter().map(|&(page, _, y, _, _)| (page, y)).collect();
    assert_eq!(edges, [(0, 20.0), (2, 96.0)]);
}

#[test]
fn an_item_with_a_height_is_as_high_as_that_on_its_pages_together() {
    // (one that is higher than its row did not come to an end)
    for (name, style) in [("flex", ROW), ("row", "display:grid;grid-auto-rows:120px")] {
        let body = format!("<div style='{style}'><div style='height:400px;background:#0f0'>{}</div><p>{}</p></div>", lines(0..3), word(3));
        let printed = print(&format!("height_{name}"), PAGE, &body);
        printed.words(4);
        assert_eq!(boxes(&printed, [0, 255, 0]), [(0, 20.0, 160.0), (1, 20.0, 160.0), (2, 20.0, 80.0)], "{name}");
    }
}

#[test]
fn a_margin_at_the_end_of_a_page_does_not_need_room() {
    // 10 lines and a margin
    let body = format!("<div style='{ROW}'><div style='margin-bottom:12px;background:#0f0'>{}</div><div style='margin-bottom:12px;background:#00f'>{}</div></div>", lines(0..20), word(20));
    let printed = print("margin", PAGE, &body);
    let found = printed.words(21);
    assert_eq!(found[19].page, 1);
    for color in [[0, 255, 0], [0, 0, 255]] {
        assert_eq!(boxes(&printed, color), [(0, 20.0, 160.0), (1, 20.0, 160.0)]);
    }
}

#[test]
fn boxes_around_a_container_that_is_split_are_as_high_as_the_part_on_the_page() {
    // (the flex container asks for the heights of its items first: it got the ones of the whole)
    let grid = format!("<div style='{GRID}'><div>{}</div><div>{}</div></div>", lines(0..14), lines(14..20));
    let body = format!("<div style='display:flex;flex-direction:column'><div style='background:#0f0'>{grid}</div></div><p>{}</p>", word(20));
    let printed = print("around", PAGE, &body);
    assert_eq!(line(printed.words(21)[20]), (1, 4.0));
    assert_eq!(boxes(&printed, [0, 255, 0]), [(0, 20.0, 160.0), (1, 20.0, 64.0)]);
    assert!(!printed.warnings.contains("counted"), "{}", printed.warnings);
}

#[test]
fn an_item_goes_on_on_a_page_of_another_width() {
    // (text was lost where the lines are not the same: the cuts were heights)
    let style = "@page{size:300px 200px;margin:20px}@page:left{margin-left:110px}";
    let body = format!("<div style='{GRID}'><p>{}</p><p>{}</p></div>", words(0..45), words(45..160));
    let found = print("widths", style, &body).words(160);
    assert!(found[..45].is_sorted_by_key(|word| word.page) && found[45..].is_sorted_by_key(|word| word.page));
    assert!(found[159].page >= 3);
}

#[test]
fn a_line_can_be_small_on_one_page_and_not_on_the_next() {
    // the first page is 160 pixels high and the second one 128, and the line is 72 high
    let style = "@page{size:300px 200px;margin:20px}@page:left{margin-left:60px;margin-top:52px}";
    for first in 0..10 {
        let body = format!("<p>{}</p><div style='{GRID}'><p style='padding:4px 0'>{}</p></div>", lines(0..first), lines(first..first + 4));
        let found = print(&format!("small_on_one_{first}"), style, &body).words(first + 4);
        assert!(found.is_sorted_by_key(|word| word.page), "{first}: {found:?}");
    }
}

#[test]
fn the_footnotes_of_the_items_are_on_the_page_of_their_calls() {
    let note = |number: usize| format!("<span style='float:footnote'>{}</span>", word(number));
    let entry = |index: usize| format!("<p>{}{}</p>", word(2 * index), note(2 * index + 1));
    let item = |indices: std::ops::Range<usize>| format!("<div>{}</div>", indices.map(entry).collect::<String>());
    let body = format!("<div style='{ROW}'>{}{}</div>", item(0..9), item(9..14));
    let found = print("footnotes", PAGE, &body).words(28);
    assert!((0..14).all(|index| found[2 * index].page == found[2 * index + 1].page), "{found:?}");
    // (those of a line that is not split, too)
    let small = format!("<p>{}</p><div style='{ROW}'>{}</div><div style='{ROW}'>{}</div>", lines(12..20), item(0..3), item(3..6));
    let found = print("footnotes_small", PAGE, &small).words(20);
    assert!((0..6).all(|index| found[2 * index].page == found[2 * index + 1].page), "{found:?}");
    // (a container in an item of such a line has no lines that anybody has asked for: this was a crash)
    let nested = format!("<p>{}{}</p><div style='{GRID}'><div><div style='{ROW}'><div>{}</div></div></div></div>", word(0), note(1), word(2));
    print("footnotes_nested", PAGE, &nested).words(3);
}

#[test]
fn the_order_of_the_items_is_the_one_that_they_are_shown_in() {
    let item = |numbers, order: i32| format!("<p style='flex:0 0 100%;order:{order}'>{}</p>", lines(numbers));
    let body = format!("<div style='display:flex;flex-wrap:wrap'>{}{}{}</div>", item(0..8, 2), item(8..16, 1), item(16..24, 0));
    let found = print("order", PAGE, &body).words(24);
    assert_eq!([line(found[16]), line(found[23]), line(found[0])], [(0, 0.0), (0, 7.0), (1, 6.0)]);
}
