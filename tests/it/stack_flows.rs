//! Flex and grid containers whose items are below each other (`flex-direction: column`, a grid with one column) are split
//! like a block container: what is in the items is in the flow that the container is in (see `docs/pagination.md`,
//! "Grids that are split").

use crate::painted_words::{PAGE, lines, on_page, print, word, words};

const COLUMN: &str = "display:flex;flex-direction:column";

#[test]
fn a_table_in_a_flex_or_a_grid_body_is_split_and_repeats_its_header() {
    // (the rows behind the first page were lost: #419)
    let rows: String = (0..24).map(|number| format!("<tr><td>{}</td></tr>", word(number))).collect();
    let table = format!("<table><thead><tr><th style='background:#0f0'>H</th></tr></thead>{rows}</table>");
    for (name, style, inside) in [
        ("table_in_flex", COLUMN, false),
        ("table_in_grid", "display:grid", false),
        ("table_in_an_item", COLUMN, true),
        ("table_in_a_grid_item", "display:grid;grid-template-columns:minmax(0,1fr)", true),
    ] {
        let body = if inside { format!("<div>{table}</div>") } else { table.clone() };
        let printed = print(name, &format!("{PAGE}body{{{style}}}"), &body);
        let found = printed.words(24);
        assert_eq!((on_page(&found, 0), on_page(&found, 1)), ((0..9).collect(), (9..18).collect()), "{name}");
        let headers: Vec<(u64, f64)> = printed.rects([0, 255, 0]).iter().map(|&(page, _, y, _, _)| (page, y)).collect();
        assert_eq!(headers, [(0, 20.0), (1, 20.0), (2, 20.0)], "{name}");
    }
}

#[test]
fn the_text_of_an_item_is_split_with_its_orphans_and_the_gap_is_not_at_the_top_of_a_page() {
    // 6 lines and a gap of 16 pixels leave 3 lines for the second item
    let body = format!("<div style='{COLUMN};gap:16px'><p>{}</p><p>{}</p><p>{}</p></div>", lines(0..6), lines(6..12), lines(12..17));
    let found = print("gap", PAGE, &body).words(17);
    assert_eq!(on_page(&found, 0), (0..9).collect::<Vec<_>>());
    assert_eq!((found[9].page, found[9].y), (1, 28.0));
    assert_eq!(on_page(&found, 1), (9..17).collect::<Vec<_>>());
    // the second item would end the page, and the gap behind it is not on the next one
    let body = format!("<div style='{COLUMN};gap:16px'><p>{}</p><p>{}</p><p>{}</p></div>", lines(0..5), lines(5..9), lines(9..12));
    let found = print("gap_at_a_break", PAGE, &body).words(12);
    assert_eq!((on_page(&found, 0), found[9].y), ((0..9).collect(), 28.0));
}

#[test]
fn the_margins_of_the_items_do_not_collapse() {
    // the ones of a block container would be 10 and 0, and the ones that adjoin the page break are discarded
    let item = |numbers| format!("<div style='margin:10px 0'><p style='margin:4px 0'>{}</p></div>", lines(numbers));
    let body = format!("<div style='{COLUMN}'>{}{}{}</div>", item(0..3), item(3..6), item(6..9));
    let found = print("margins", PAGE, &body).words(9);
    assert_eq!([found[0].y, found[3].y], [20.0 + 14.0 + 8.0, 20.0 + 14.0 + 48.0 + 28.0 + 8.0]);
    // (the margin of an item is truncated at the top of the page, and the one of the paragraph is in the item)
    assert_eq!((found[6].page, found[6].y), (1, 20.0 + 4.0 + 8.0));
}

#[test]
fn an_item_that_is_as_wide_as_its_content_has_one_width_on_all_pages() {
    // the longest line is on the first page: the box has its width on the second one, too, and is where it was
    let text = format!("{}<br>{}", words(0..5), lines(5..25));
    let item = format!("<p style='background:#0f0'>{text}</p>");
    for (name, align) in [("center", "align-items:center"), ("end", "align-items:flex-end"), ("rtl", "align-items:flex-start;direction:rtl")] {
        let printed = print(&format!("width_{name}"), PAGE, &format!("<div style='{COLUMN};{align}'>{item}</div>"));
        printed.words(25);
        let boxes: Vec<(u64, f64, f64)> = printed.rects([0, 255, 0]).iter().map(|&(page, x, _, width, _)| (page, x, width)).collect();
        assert_eq!(boxes.len(), 3, "{name}: {boxes:?}");
        assert!(boxes[0].2 < 200.0, "{name}: {boxes:?}");
        assert!(boxes.iter().all(|&(_, x, width)| (x, width) == (boxes[0].1, boxes[0].2)), "{name}: {boxes:?}");
    }
    // (and with margins that are `auto`)
    let printed = print("width_auto_margins", PAGE, &format!("<div style='{COLUMN}'><div style='margin:0 auto'>{item}</div></div>"));
    let boxes: Vec<(f64, f64)> = printed.rects([0, 255, 0]).iter().map(|&(_, x, _, width, _)| (x, width)).collect();
    assert!(boxes.len() == 3 && boxes.iter().all(|&at| at == boxes[0]), "{boxes:?}");
}

#[test]
fn a_stack_in_a_stack_and_in_columns_is_split() {
    let section = |first: usize| {
        let (title, text) = (word(first), lines(first + 1..first + 6));
        format!("<section style='{COLUMN};border:1px solid;padding:3px'><h4>{title}</h4><p>{text}</p></section>")
    };
    let sections: String = (0..5).map(|index| section(index * 6)).collect();
    let nested = print("nested", PAGE, &format!("<main style='{COLUMN};gap:8px'>{sections}</main>")).words(30);
    assert!(nested.is_sorted_by_key(|word| word.page) && nested[29].page == 3, "{nested:?}");
    // (the first section has 104 pixels, and there is room for the title of the second one and a line, which is not
    // left alone)
    assert_eq!(on_page(&nested, 0), (0..7).collect::<Vec<_>>());
    let columns = print("columns", PAGE, &format!("<div style='columns:2;column-gap:0'><main style='{COLUMN}'>{sections}</main></div>")).words(30);
    let places: Vec<(u64, f64)> = columns.iter().map(|word| (word.page, word.x)).collect();
    assert!(places.is_sorted_by(|a, b| a <= b), "{places:?}");
    assert_eq!(columns[29].page, 1);
}

#[test]
fn the_breaks_of_the_items_are_kept() {
    let item = |numbers, style: &str| format!("<div style='{style}'><p>{}</p></div>", lines(numbers));
    let body = |middle: &str| format!("<div style='{COLUMN}'>{}{}{}</div>", item(0..4, ""), item(4..8, middle), item(8..14, ""));
    let forced = print("break_before", PAGE, &body("break-before:page;margin-top:8px")).words(14);
    assert_eq!(on_page(&forced, 0), (0..4).collect::<Vec<_>>());
    // (the margin behind a forced break is kept)
    assert_eq!(forced[4].y, 36.0);
    let avoided = print("break_after", PAGE, &body("break-after:avoid")).words(14);
    assert_eq!(on_page(&avoided, 0), (0..10).collect::<Vec<_>>());
    let whole = format!("<div style='{COLUMN}'>{}{}</div>", item(0..6, ""), item(6..12, "break-inside:avoid"));
    assert_eq!(on_page(&print("break_inside", PAGE, &whole).words(12), 0), (0..6).collect::<Vec<_>>());
}

#[test]
fn the_footnotes_of_the_items_are_on_the_page_of_their_calls() {
    let note = |number: usize| format!("<span style='float:footnote'>{}</span>", word(number));
    let item = |index: usize| format!("<p>{}{}<br>{}</p>", word(3 * index), note(3 * index + 2), word(3 * index + 1));
    let body = format!("<div style='{COLUMN};gap:4px'>{}</div>", (0..8).map(item).collect::<String>());
    let found = print("footnotes", PAGE, &body).words(24);
    assert!((0..8).all(|index| found[3 * index].page == found[3 * index + 2].page), "{found:?}");
    assert!(found[23].page > 0);
}
