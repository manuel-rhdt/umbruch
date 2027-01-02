//! The heights of flex items, grid items, table cells and inline blocks with floats beside their text
//! (`float: left` and `right`). The container asks for the height of an item before it lays it out, and the
//! lines beside a float are only known from a layout.

use crate::painted_words::{PAGE, lines, on_page, print, word, words};

const ROW: &str = "display:flex";
const COLUMN: &str = "display:flex;flex-direction:column";
/// All of the documents fit on it.
const ONE_PAGE: &str = "@page{size:300px 900px;margin:20px}";

fn float(width: u32, height: u32) -> String {
    format!("<div style='float:left;width:{width}px;height:{height}px'></div>")
}

#[test]
fn what_is_behind_a_container_is_below_the_lines_beside_a_float_in_it() {
    // (at half of the width of the page, and at all of it)
    let half = |text: &str| format!("<div style='width:130px;overflow:hidden'>{text}</div>");
    let all = |text: &str| format!("<div style='overflow:hidden'>{text}</div>");
    let text = format!("{}<p>{}</p>", float(60, 40), words(0..30));
    let last = |name: &str, body: &str| {
        let printed = print(name, ONE_PAGE, &format!("{body}<p>{}</p>", word(30)));
        assert!(!printed.warnings.contains("counted"), "{name}: {}", printed.warnings);
        printed.words(31).iter().map(|word| word.y).collect::<Vec<_>>()
    };
    let expected = (last("half", &half(&text)), last("all", &all(&text)));
    assert!(expected.0[30] > expected.1[30] && expected.1[0] == expected.1[1], "{expected:?}");
    let two = "grid-template-columns:1fr 1fr";
    for (name, body) in [
        ("row", format!("<div style='{ROW}'><div style='flex:1'>{text}</div><div style='flex:1'></div></div>")),
        ("grid", format!("<div style='display:grid;{two}'><div>{text}</div></div>")),
        ("table", format!("<table style='table-layout:fixed'><tr><td>{text}</td><td></td></tr></table>")),
        ("inline_block", format!("<div><div style='display:inline-block;vertical-align:top;width:130px'>{text}</div></div>")),
        ("nested", format!("<div style='display:grid;{two}'><div><div style='{COLUMN}'><div><div style='{ROW}'><div>{text}</div></div></div></div></div></div>")),
    ] {
        assert_eq!(last(name, &body), expected.0, "{name}");
    }
    for (name, body) in [
        ("column", format!("<div style='{COLUMN}'><div>{text}</div></div>")),
        ("column_start", format!("<div style='{COLUMN};align-items:flex-start'><div>{text}</div></div>")),
        ("one_column", format!("<div style='display:grid'><div>{text}</div></div>")),
    ] {
        assert_eq!(last(name, &body), expected.1, "{name}");
    }
}

#[test]
fn an_item_that_is_aligned_to_the_end_is_as_high_as_its_lines_beside_a_float() {
    let text = format!("{}<p>{}</p>", float(60, 40), words(0..30));
    // (the grid is as high as the item beside it, which has 20 lines)
    let grid = format!("<div style='display:grid;height:100%'><div style='align-self:end'>{text}</div></div>");
    let body = format!("<div style='display:grid;grid-template-columns:1fr 1fr'>{grid}<div>{}</div></div>", lines(30..50));
    let found = print("aligned", ONE_PAGE, &body).words(50);
    assert_eq!((found[29].y, found[49].y), (20.0 + 320.0 - 8.0, 20.0 + 320.0 - 8.0));
    // a grid that has the height of the item: the item is at the top of it
    let body = format!("<div style='{ROW}'><div><div style='display:grid'><div style='align-self:end'>{text}</div></div></div></div>");
    assert_eq!(print("aligned_alone", ONE_PAGE, &body).words(30)[0].y, 28.0);
}

#[test]
fn the_floats_in_the_items_of_a_stack_are_counted() {
    // 6 lines, and a float of 80 below them that has no room: words were lost behind it
    // (`widows` moves a line that has room beside the 4 to the third page)
    for (name, style) in [("column", COLUMN), ("grid", "display:grid"), ("nested", COLUMN)] {
        let item = format!("<div><p>{}</p>{}</div>", lines(4..6), float(60, 80));
        let item = if name == "nested" { format!("<div style='{style}'>{item}</div>") } else { item };
        let body = format!("<p>{}</p><div style='{style}'>{item}</div><p>{}</p>", lines(0..4), lines(6..12));
        let printed = print(&format!("counted_{name}"), PAGE, &body);
        assert!(!printed.warnings.contains("counted"), "{name}: {}", printed.warnings);
        let found = printed.words(12);
        assert_eq!((on_page(&found, 0), on_page(&found, 1)), ((0..6).collect(), (6..10).collect()), "{name}: {found:?}");
        // (the text behind the item is below the float)
        assert_eq!(found[6].y, 20.0 + 80.0 + 8.0, "{name}");
    }
}

#[test]
fn text_that_has_no_room_beside_a_float_in_a_narrow_layout_goes_beside_it_in_a_wide_one() {
    // (the table is also laid out as narrow as it can be, where the word is below the float)
    let table = format!("<table><tr><td><div>{}<p>{}</p></div></td></tr></table>", float(80, 50), word(0));
    let body = format!("<div style='display:grid;grid-template-columns:1fr'><div style='min-width:0'><div style='{COLUMN}'>{table}</div></div></div>");
    let printed = print("narrow_and_wide", PAGE, &body);
    assert!(!printed.warnings.contains("counted"), "{}", printed.warnings);
    let found = printed.words(1)[0];
    assert_eq!((found.x, found.y), (100.0, 28.0));
}

#[test]
fn an_empty_box_behind_one_that_is_too_high_has_no_page_of_its_own() {
    // (the page is 160 high)
    // (an image is not split)
    let high = "<svg style='display:block' width=100 height=400></svg>";
    let float = "<svg style='float:left' width=100 height=400></svg>";
    let clear = "<div style='clear:both'></div>";
    let pages = |name: &str, body: &str| {
        let mut printed = print(&format!("blank_{name}"), PAGE, body);
        // (which is the lower part of the high box, and [`Printed::words`] takes it for words)
        assert_eq!(printed.warnings.matches("not printed").count(), 1, "{name}: {}", printed.warnings);
        printed.warnings.clear();
        (printed.dump["css_paint_plan"]["pages"].as_array().unwrap().len(), printed)
    };
    for (name, body) in [
        ("box", format!("{high}<div></div>")),
        ("float", format!("{float}{clear}")),
        ("float_and_text", format!("{float}<p>text</p>{clear}")),
        ("float_in_a_box", format!("<div>{float}{clear}</div><div><div></div></div>")),
        ("float_in_an_item", format!("<div style='{COLUMN}'><div>{float}{clear}</div></div>")),
    ] {
        assert_eq!(pages(name, &body).0, 1, "{name}");
    }
    // what is to be seen, or asks for a page, has one
    let last = word(0);
    for (name, body) in [
        ("text", format!("{high}<p>{last}</p>")),
        ("overflow", format!("{high}<div style='height:0'>{last}</div>")),
        ("text_behind", format!("{float}{clear}<p>{last}</p>")),
        ("text_behind_an_item", format!("<div style='{COLUMN}'><div>{float}{clear}</div></div><p>{last}</p>")),
        ("positioned", format!("{high}<div><div style='position:absolute'>{last}</div></div>")),
        ("page_float", format!("{high}<div><div style='float:top'>{last}</div></div>")),
    ] {
        let (pages, printed) = pages(name, &body);
        assert_eq!((pages, printed.words(1)[0].page), (2, 1), "{name}");
    }
    for (name, body) in [
        ("break", format!("{high}<div style='break-before:page'></div>")),
        ("padding", format!("{high}<div style='padding-top:5px'></div>")),
        ("shadow", format!("{high}<div style='box-shadow:0 0 0 4px red'></div>")),
    ] {
        assert_eq!(pages(name, &body).0, 2, "{name}");
    }
    // a box that is split has the pages it needs, and an empty one behind it that ends with a page has none either
    for (height, count) in [(400, 3), (480, 3), (481, 4)] {
        let printed = print(&format!("blank_split_{height}"), PAGE, &format!("<div style='height:{height}px'></div><div></div>"));
        assert_eq!(printed.warnings.matches("not printed").count(), 0, "{}", printed.warnings);
        assert_eq!(printed.dump["css_paint_plan"]["pages"].as_array().unwrap().len(), count, "{height}");
    }
}

#[test]
fn deeply_nested_containers_do_not_multiply_the_work() {
    // (every level asked for the heights of all the levels in it a few times over: this took minutes)
    let start = std::time::Instant::now();
    for (name, style) in [("columns", COLUMN), ("grids", "display:grid")] {
        let open: String = (0..16).map(|_| format!("<div style='{style}'><div>{}", float(4, 20))).collect();
        let body = format!("{open}<p>{}</p>{}", lines(0..30), "</div></div>".repeat(16));
        let found = print(&format!("deep_{name}"), PAGE, &body).words(30);
        assert_eq!(on_page(&found, 1).len(), 10, "{name}: {found:?}");
    }
    assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
}
