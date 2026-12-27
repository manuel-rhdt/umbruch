//! Table rows that cells span (`rowspan`) are split together: each of the cells goes on from page to page on its own, and a
//! row ends where the last of the cells that end in it does (see `docs/pagination.md`, "Table rows that are split", and #420).

use crate::painted_words::{PAGE, Word, lines, on_page, print, word, words};

/// Rows with one cell each, with these words.
fn rows(numbers: std::ops::Range<usize>) -> String {
    numbers.map(|number| format!("<tr><td>{}</td></tr>", word(number))).collect()
}

/// The same rows, and in front of them a cell that spans all of them.
fn joined(cell: &str, numbers: std::ops::Range<usize>) -> String {
    rows(numbers.clone()).replacen("<tr>", &format!("<tr><td rowspan={}>{cell}</td>", numbers.len()), 1)
}

fn place(word: &Word) -> (u64, f64) {
    (word.page, word.y)
}

#[test]
fn the_page_ends_between_rows_that_a_cell_spans() {
    let table = format!("<table>{}</table>", joined(&word(0), 1..25));
    let printed = print("between", PAGE, &table).words(25);
    let pages: Vec<Vec<usize>> = (0..3).map(|page| on_page(&printed, page)).collect();
    assert_eq!(pages, [(0..11).collect::<Vec<_>>(), (11..21).collect(), (21..25).collect()]);

    // and in columns
    let columns = format!("<div style='columns:2;column-gap:0'>{table}</div><p>{}</p>", word(25));
    let printed = print("between_in_columns", PAGE, &columns).words(26);
    assert_eq!(on_page(&printed, 0), (0..21).collect::<Vec<_>>());
    assert_eq!((printed[11].x - printed[1].x, printed[11].y), (130.0, printed[1].y));
}

#[test]
fn a_cell_goes_on_beside_the_rows_that_it_spans() {
    // three rows, of which the cell is as high as 24 lines
    let table = format!("<table>{}</table><p>{}</p>", joined(&lines(0..24), 24..27), word(27));
    let printed = print("beside", PAGE, &table).words(28);
    assert_eq!(on_page(&printed[..24], 0), (0..10).collect::<Vec<_>>());
    assert_eq!(on_page(&printed[..24], 1), (10..20).collect::<Vec<_>>());
    assert!(printed[24..28].is_sorted_by_key(|word| word.page), "{printed:?}");
    // the table ends below the cell
    assert_eq!(place(&printed[27]), (2, printed[23].y + 16.0));
}

#[test]
fn a_row_ends_where_the_last_of_the_cells_that_end_in_it_does() {
    // the first row has 14 lines, and the cell that spans both has a box of 6 lines and one of 8, neither of which is split
    let boxes = format!("<p style='height:96px;break-inside:avoid'>{}</p><p style='height:128px;break-inside:avoid'>{}</p>", word(0), word(1));
    let table = |second: &str| format!("<table><tr><td>{}<td rowspan=2>{boxes}<tr><td {second}>{}</table><p>{}</p>", lines(2..16), word(16), word(17));
    let printed = print("ends", PAGE, &table("")).words(18);
    assert_eq!((place(&printed[0]), place(&printed[1])), ((0, printed[2].y), (1, printed[12].y)));
    // the second row is directly behind the first one, although the cell beside it goes on
    assert_eq!(place(&printed[16]), (1, printed[15].y + 16.0));
    // and it ends with the cell, which is 8 lines high on this page
    assert_eq!(place(&printed[17]), (1, printed[1].y + 128.0));

    // a row that is higher than what is left of the cell counts
    let printed = print("ends_with_a_height", PAGE, &table("style='height:80px'")).words(18);
    assert_eq!(place(&printed[17]), (1, printed[16].y + 80.0));
}

#[test]
fn rows_that_are_joined_by_more_than_one_cell_go_on_in_every_cell() {
    // a cell of 14 lines spans the first two rows, and one of 20 lines the last two
    let table = format!(
        "<table><tr><td rowspan=2>{}<td>{}<td>{}<tr><td rowspan=2>{}<td>{}<tr><td>{}<td>{}</table>",
        lines(0..14), word(14), word(15), lines(16..36), word(36), word(37), word(38)
    );
    let printed = print("chain", PAGE, &table).words(39);
    for cell in [0..14, 16..36] {
        assert!(printed[cell].is_sorted_by_key(|word| word.page), "{printed:?}");
    }
    // the second cell starts on the page of its row, next to the first one
    assert_eq!(printed[16].page, 0);
    assert_eq!(printed[16].y, printed[36].y);
    // the last row starts where the first cell ends
    assert_eq!(place(&printed[37]), (1, printed[13].y + 16.0));
    assert_eq!(place(&printed[38]), place(&printed[37]));
}

#[test]
fn rows_of_up_to_half_a_page_stay_together() {
    // (five lines of ten)
    let body = |count: usize| format!("<p>{}</p><table>{}</table>", lines(0..7), joined("x", 7..7 + count));
    let small = print("small", PAGE, &body(5)).words(12);
    assert_eq!(on_page(&small, 0), (0..7).collect::<Vec<_>>());
    let bigger = print("bigger", PAGE, &body(6)).words(13);
    assert_eq!(on_page(&bigger, 0), (0..10).collect::<Vec<_>>());
}

#[test]
fn the_breaks_between_rows_count_if_a_cell_spans_them() {
    let table = |cell: &str, row: &str| {
        let row = |number: usize| if number == 4 { format!("<tr style='{row}'><td>{}", word(number)) } else { format!("<tr><td>{}", word(number)) };
        let rows: String = (0..12).map(row).collect();
        format!("<table>{}</table>", rows.replacen("<tr>", &format!("<tr><td rowspan=12 style='{cell}'>{}", word(12)), 1))
    };
    let first_page = |name: &str, body: &str| on_page(&print(name, PAGE, body).words(13)[..12], 0).len();
    assert_eq!(first_page("allowed", &table("", "")), 10);
    assert_eq!(first_page("forced", &table("", "break-before:page")), 4);
    assert_eq!(first_page("column", &table("", "break-before:column")), 10);
    // the page has room for ten rows, the first of which is not to be in front of the break alone
    let avoid = table("", "").replace("<tr><td><b style='background:#000ac8'", "<tr style='break-before:avoid'><td><b style='background:#000ac8'");
    assert_ne!(avoid, table("", ""));
    assert_eq!(first_page("avoid", &avoid), 9);
    // a cell that is not to be split takes its rows to a page that has room for all of them, if there is one
    let below = |cell: &str, count: usize| {
        let table = joined("x", 4..4 + count).replacen("<td", &format!("<td style='{cell}'"), 1);
        on_page(&print(&format!("cell_{}_{count}", cell.len()), PAGE, &format!("{}<table>{table}</table>", lines(0..4))).words(4 + count), 0).len()
    };
    assert_eq!((below("", 9), below("break-inside:avoid", 9)), (10, 4));
    assert_eq!(below("break-inside:avoid", 14), 10);
}

#[test]
fn a_forced_break_in_a_cell_that_spans_rows_does_not_end_the_page_beside_it() {
    let cell = format!("{}<p style='break-before:page'>{}</p>", word(0), word(1));
    let printed = print("forced_in_cell", PAGE, &format!("<table>{}</table>", joined(&cell, 2..16))).words(16);
    assert_eq!(on_page(&printed, 0), [0].into_iter().chain(2..12).collect::<Vec<_>>());
    assert_eq!(place(&printed[1]), (1, printed[12].y));
}

#[test]
fn rows_with_heights_are_as_high_on_their_pages_together() {
    // the cell is 300 pixels high, and the second row as well: no word is lost, and nothing is higher than a page (#420)
    let table = format!(
        "<table><tr><td rowspan=2 style='background:#0f0'>{}<td>{}<tr style='height:300px'><td style='background:#00f'>{}</table>",
        lines(0..12), word(12), word(13)
    );
    let printed = print("heights", PAGE, &table);
    printed.words(14);
    let heights = |color| printed.rects(color).iter().map(|&(page, _, _, _, height)| (page, height)).collect::<Vec<_>>();
    assert_eq!(heights([0, 0, 255]), [(0, 144.0), (1, 156.0)]);
    assert_eq!(heights([0, 255, 0]), [(0, 160.0), (1, 156.0)]);
}

#[test]
fn the_header_and_the_footer_are_next_to_the_rows() {
    let head = "<thead><tr><th colspan=2 style='background:#0f0'>H</th></tr></thead>";
    let foot = "<tfoot><tr><td colspan=2 style='background:#00f'>F</td></tr></tfoot>";
    let tops = |name: &str, body: &str, count: usize| {
        let printed = print(name, PAGE, &format!("<table style='border-spacing:0'>{head}{foot}{body}</table>"));
        let words = printed.words(count);
        let of = |color| {
            let mut found: Vec<(u64, f64)> = printed.rects(color).iter().map(|&(page, _, y, ..)| (page, y)).collect();
            // (the last footer is painted first: it is the one of the document)
            found.sort_by_key(|&(page, _)| page);
            found
        };
        (words, of([0, 255, 0]), of([0, 0, 255]))
    };
    // rows of 30 pixels: four of them are on a page, which has 8 left. The footer is behind the last one, not at the bottom.
    let high = joined("x", 0..9).replace("<tr>", "<tr style='height:30px'>");
    let (words, headers, footers) = tops("next_to_rows", &high, 9);
    assert_eq!((0..3).map(|page| on_page(&words, page).len()).collect::<Vec<_>>(), [4, 4, 1]);
    assert_eq!(headers, [(0, 20.0), (1, 20.0), (2, 20.0)]);
    assert_eq!(footers, [(0, 156.0), (1, 156.0), (2, 66.0)]);
    // but it is at the bottom if the cell has more text than there is room for
    let (_, _, footers) = tops("next_to_text", &joined(&lines(0..20), 20..22), 22);
    assert_eq!(footers[..2], [(0, 164.0), (1, 164.0)]);
}

#[test]
fn a_footnote_of_a_cell_that_spans_rows_is_on_the_page_of_its_call() {
    let note = |number: usize| format!("<span style='float:footnote'>{}</span>", word(number));
    let cell = format!("{}{}<br>{}{}", lines(0..4), note(40), lines(4..16), note(41));
    let printed = print("footnotes", PAGE, &format!("<table>{}</table>", joined(&cell, 16..40))).words(42);
    assert_eq!((printed[3].page, printed[40].page), (0, 0));
    assert_eq!((printed[15].page, printed[41].page), (1, 1));
}

#[test]
fn a_row_with_a_float_is_as_high_as_the_text_beside_the_float_makes_it() {
    // the text has 9 lines without the float, for which a page has room, and 13 with it
    let float = format!("<div style='float:left;width:70px'>{}</div>", lines(0..8));
    let table = format!(
        "<table style='table-layout:fixed'><tr><td>{}<td rowspan=2>{}<tr style='break-before:page'><td>{float}{}</table>",
        word(44), lines(45..60), words(8..44)
    );
    let printed = print("float", PAGE, &table).words(60);
    // (the pages are from 20 to 180)
    assert!(printed.iter().all(|word| word.y > 20.0 && word.y < 180.0), "{printed:?}");
    assert!(printed[8..44].is_sorted_by_key(|word| word.page), "{printed:?}");
}

#[test]
fn a_cell_with_content_as_high_as_itself_stays_on_one_page() {
    // (the height would be `auto` if the cell was cut)
    let table = format!("<table>{}</table>", joined("<div style='height:100%;width:9px;background:#0f0'></div>", 4..12));
    let printed = print("percentage", PAGE, &format!("{}{table}", lines(0..4)));
    assert_eq!(on_page(&printed.words(12), 0), [0, 1, 2, 3]);
    assert_eq!(printed.rects([0, 255, 0]).iter().map(|&(page, _, _, _, height)| (page, height)).collect::<Vec<_>>(), [(1, 128.0)]);
}

#[test]
fn rows_go_on_on_a_page_of_another_width() {
    let style = "@page{size:300px 200px;margin:20px}@page:left{margin-left:110px;margin-top:50px}";
    let table = format!("<table style='table-layout:fixed'>{}</table>", joined(&words(0..60), 60..84));
    let printed = print("widths", style, &table).words(84);
    for cell in [0..60, 60..84] {
        assert!(printed[cell].is_sorted_by_key(|word| word.page), "{printed:?}");
    }
    // (the second page has room for eight lines, and it is narrower: the second column starts further to the right there)
    assert_eq!((0..3).map(|page| on_page(&printed[60..], page).len()).collect::<Vec<_>>(), [10, 8, 6]);
    assert_eq!(printed[60].x, 150.0);
    assert!(on_page(&printed[60..], 1).iter().all(|&number| printed[60 + number].x == 195.0), "{printed:?}");
}

/// A break between the items of a flex container that is for columns only does not end the page.
#[test]
fn a_column_break_between_flex_lines_does_not_end_the_page() {
    let items = |value: &str| {
        let item = |number: usize| format!("<div style='width:100%;{}'>{}</div>", if number == 1 { value } else { "" }, word(number));
        format!("<div style='display:flex;flex-wrap:wrap'>{}</div>", (0..3).map(item).collect::<String>())
    };
    let column = print("flex_column_break", PAGE, &items("break-before:column")).words(3);
    assert_eq!(on_page(&column, 0), [0, 1, 2]);
    let page = print("flex_page_break", PAGE, &items("break-before:page")).words(3);
    assert_eq!(on_page(&page, 0), [0]);
    // (it does end the column)
    let columns = print("flex_in_columns", PAGE, &format!("<div style='columns:2;column-gap:0'>{}</div>", items("break-before:column"))).words(3);
    assert_eq!((columns[1].x - columns[0].x, columns[1].y), (130.0, columns[0].y));
}
