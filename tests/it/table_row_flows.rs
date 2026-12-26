//! The cells of a table row that is split over pages are flows of their own, beside each other (see
//! `docs/pagination.md`, "Contents that are beside each other"): what a page has of each cell is
//! chosen by the rules that choose what a page has of the document.
//!
//! Every word of the documents has a background of its own color, so that the layout dump says
//! where it is: each has to be painted once, on a page.

use crate::common;

use serde_json::Value;

/// The page is 260 x 160 pixels inside of its margins, which is 10 lines.
const PAGE: &str = "@page{size:300px 200px;margin:20px}";
/// (everything is bold, as the words are: a line with two fonts can be higher than its `line-height`)
const STYLE: &str = "body{margin:0;font:bold 12px/16px serif}p,h4{margin:0}table{border-spacing:0;width:100%}\
                     td,th{padding:0;text-align:left}td{vertical-align:top}";

/// Where a word is painted: its left edge and its middle.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Word {
    page: u64,
    x: f64,
    y: f64,
}

/// The word with this number.
fn word(number: usize) -> String {
    format!("<b style='background:#{:02x}{:02x}c8'>word</b>", number / 256, number % 256)
}

fn words(numbers: std::ops::Range<usize>) -> String {
    numbers.map(word).collect::<Vec<_>>().join(" ")
}

/// Lines of one word each.
fn lines(numbers: std::ops::Range<usize>) -> String {
    numbers.map(word).collect::<Vec<_>>().join("<br>")
}

struct Printed {
    dump: Value,
    /// The height of the pages, which `style` starts with.
    height: f64,
    warnings: String,
}

fn print(name: &str, style: &str, body: &str) -> Printed {
    let dir = common::tmp_dir(module_path!());
    let input = dir.join(format!("{name}.html"));
    std::fs::write(&input, format!("<!DOCTYPE html><html lang=en><title>t</title><style>{STYLE}{style}</style>{body}")).unwrap();
    let output = common::umbruch()
        .unwrap()
        .arg("--dump-layout")
        .arg("-")
        .arg(&input)
        .arg(dir.join(format!("{name}.pdf")))
        .output()
        .unwrap();
    let warnings = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "{name}: {warnings}");
    let size = style.strip_prefix("@page{size:").and_then(|rest| rest.split_once("px;")).expect("the size of the pages is known").0;
    let height = size.rsplit(' ').next().unwrap().parse().unwrap();
    Printed { dump: serde_json::from_slice(&output.stdout).unwrap(), height, warnings }
}

impl Printed {
    /// The painted rectangles of a color, as `(page, x, y, width, height)`.
    fn rects(&self, color: [u8; 3]) -> Vec<(u64, f64, f64, f64, f64)> {
        let color = serde_json::json!([color[0], color[1], color[2], 255]);
        let number = |rect: &Value, key: &str| rect[key].as_f64().unwrap();
        self.dump["paint"]["rects"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|rect| rect["color"] == color)
            .map(|rect| (rect["page"].as_u64().unwrap(), number(rect, "x"), number(rect, "y"), number(rect, "width"), number(rect, "height")))
            .collect()
    }

    /// Where the words with the numbers `0..count` are, each of which has to be painted once, on its page.
    fn words(&self, count: usize) -> Vec<Word> {
        assert!(!self.warnings.contains("not printed"), "{}", self.warnings);
        let mut found: Vec<Vec<Word>> = vec![vec![]; count];
        let list = |name: &str| self.dump["paint"][name].as_array().unwrap().clone();
        let number = |value: &Value| value.as_f64().unwrap();
        // (the background of a box in a line is a thick line)
        let lines = list("lines").into_iter().map(|line| {
            let word = Word { page: line["page"].as_u64().unwrap(), x: number(&line["from"][0]), y: number(&line["from"][1]) };
            (line["color"].clone(), word, number(&line["thickness"]))
        });
        let blocks = list("rects").into_iter().map(|rect| {
            let height = number(&rect["height"]);
            let word = Word { page: rect["page"].as_u64().unwrap(), x: number(&rect["x"]), y: number(&rect["y"]) + height / 2.0 };
            (rect["color"].clone(), word, height)
        });
        for (color, word, height) in lines.chain(blocks) {
            let color: Vec<usize> = color.as_array().unwrap().iter().map(|part| part.as_u64().unwrap() as usize).collect();
            let index = color[0] * 256 + color[1];
            if color[2] == 0xc8 && index < count {
                let (top, bottom) = (word.y - height / 2.0, word.y + height / 2.0);
                assert!(top >= 0.0 && bottom <= self.height, "word {index} on page {} is at {top}..{bottom} of {}", word.page, self.height);
                found[index].push(word);
            }
        }
        let wrong: Vec<(usize, &Vec<Word>)> = found.iter().enumerate().filter(|(_, at)| at.len() != 1).collect();
        assert!(wrong.is_empty(), "every word is painted once: {} are not, {:?}", wrong.len(), &wrong[..wrong.len().min(9)]);
        found.into_iter().map(|at| at[0]).collect()
    }
}

/// The numbers of the words that are on a page.
fn on_page(words: &[Word], page: u64) -> Vec<usize> {
    (0..words.len()).filter(|&number| words[number].page == page).collect()
}

#[test]
fn a_row_with_pictures_or_heights_is_split_as_one_with_text() {
    // (four boxes of 70 pixels, of which two fit on a page: #415)
    let tall = |number: usize| word(number).replace("style='", "style='display:inline-block;height:70px;vertical-align:top;");
    let body = |cell: String| format!("<p>Text</p><table><tr><td>{cell}</td></tr></table>");
    let pictures = print("pictures", PAGE, &body((0..4).map(tall).collect::<Vec<_>>().join("<br>"))).words(4);
    assert_eq!(pictures.iter().map(|word| word.page).collect::<Vec<_>>(), [0, 0, 1, 1], "{pictures:?}");
    let padded = |number: usize| format!("<div style='padding:27px 0'>{}</div>", word(number));
    let padded = print("padding", PAGE, &body((0..4).map(padded).collect())).words(4);
    assert_eq!(padded.iter().map(|word| word.page).collect::<Vec<_>>(), [0, 0, 1, 1], "{padded:?}");
}

#[test]
fn a_cell_with_a_height_is_as_high_on_its_pages_together() {
    // 300 pixels are more than a page of 160: the background goes on until the row has its height
    let printed = print("height", PAGE, "<table><tr><td style='height:300px;background:#0f0'>x</td></tr></table>");
    assert!(!printed.warnings.contains("not printed"), "{}", printed.warnings);
    let green = printed.rects([0, 255, 0]);
    let heights: Vec<(u64, f64)> = green.iter().map(|&(page, _, _, _, height)| (page, height)).collect();
    assert_eq!(heights, [(0, 160.0), (1, 140.0)], "{green:?}");
}

#[test]
fn the_text_of_a_cell_of_a_split_row_starts_at_its_top() {
    // (`vertical-align: middle` is the default of the cells of a table: #422)
    let style = format!("{PAGE}td{{vertical-align:middle}}");
    let printed = print("middle", &style, &format!("<table><tr><td>{}<td>{}</table>", word(0), lines(1..21))).words(21);
    assert_eq!((printed[0].page, printed[0].y), (printed[1].page, printed[1].y), "{printed:?}");
}

#[test]
fn the_breaks_of_a_box_in_a_cell_are_kept() {
    // a forced break ends the page in its cell, and the other cell fills the page (#423)
    let cell = format!("{}<h4 style='break-before:page'>{}</h4>{}", lines(0..4), word(4), lines(5..9));
    let forced = print("forced", PAGE, &format!("<table><tr><td>{cell}</td><td>{}</td></tr></table>", lines(9..24))).words(24);
    assert_eq!(on_page(&forced, 0), [0, 1, 2, 3].into_iter().chain(9..19).collect::<Vec<_>>());
    assert_eq!((forced[4].page, forced[4].y), (1, forced[19].y), "the heading is at the top of the next page");

    // a heading is on the page of its text
    let cell = format!("<p>{}</p><h4 style='break-after:avoid'>{}</h4><p>{}</p>", lines(0..9), word(9), lines(10..20));
    let heading = print("heading", PAGE, &format!("<table><tr><td>{cell}</td></tr></table>")).words(20);
    assert_eq!(on_page(&heading, 0), (0..9).collect::<Vec<_>>());

    // a box that is not to be split is on the next page as a whole
    let cell = format!("<p>{}</p><p style='break-inside:avoid'>{}</p>", lines(0..6), lines(6..14));
    let avoid = print("avoid", PAGE, &format!("<table><tr><td>{cell}</td></tr></table>")).words(14);
    assert_eq!(on_page(&avoid, 0), (0..6).collect::<Vec<_>>());
}

#[test]
fn a_row_group_that_is_not_to_be_split_is_whole_if_a_page_has_room_for_it() {
    let style = format!("{PAGE}tbody{{break-inside:avoid}}caption{{text-align:left}}");
    // between its rows
    let rows = |numbers: std::ops::Range<usize>| numbers.map(|number| format!("<tr><td>{}</td></tr>", word(number))).collect::<String>();
    let groups = print("groups", &style, &format!("<table><tbody>{}</tbody><tbody>{}</tbody></table>", rows(0..6), rows(6..13))).words(13);
    assert_eq!(on_page(&groups, 0), (0..6).collect::<Vec<_>>());
    // and inside of a row, although the caption is alone on its page then (what the document asks for counts more)
    let table = format!("<table><caption>{}</caption><tbody><tr><td>{}</td></tr></tbody></table>", word(0), lines(1..11));
    let caption = print("caption", &style, &table).words(11);
    assert_eq!(on_page(&caption, 0), [0]);
}

#[test]
fn a_row_goes_on_with_the_next_word_on_a_page_of_another_width() {
    let style = "@page{size:300px 200px;margin:20px}@page:left{margin-left:110px;margin-top:50px}";
    let body = format!("<table style='table-layout:fixed'><tr><td><p>{}</p><p>{}</p></td><td>{}</td></tr></table>", words(0..60), words(60..150), words(150..210));
    let printed = print("widths", style, &body).words(210);
    for cell in [0..150, 150..210] {
        assert!(printed[cell.clone()].is_sorted_by_key(|word| word.page), "{printed:?}");
    }
    // (the second page is narrower, and the second cell starts further to the left on it)
    let starts = |page| on_page(&printed[150..], page).iter().map(|&number| printed[150 + number].x).fold(f64::MAX, f64::min);
    assert_eq!((starts(0), starts(1)), (150.0, 195.0));
}

#[test]
fn a_grid_or_a_flex_container_in_a_cell_is_split_between_its_items() {
    // (#416: the items were on both pages, or on none)
    let items = |numbers: std::ops::Range<usize>| numbers.map(|number| format!("<div style='width:60px'>{}</div>", word(number))).collect::<String>();
    for (name, display) in [("grid", "grid"), ("flex_column", "flex;flex-direction:column"), ("flex_wrap", "flex;flex-wrap:wrap")] {
        let body = format!("<p>Text</p><table><tr><td><div style='display:{display}'>{}</div></td><td>{}</td></tr></table>", items(0..60), word(60));
        let printed = print(name, PAGE, &body).words(61);
        assert!(printed[..60].is_sorted_by_key(|word| word.page), "{name}: {printed:?}");
        assert!(printed[59].page > 0);
    }
    // one that fits on an empty page, but not below the header that every page has
    let head = "<thead><tr><th style='height:48px'>H</th></tr></thead>";
    let body = format!("<table>{head}<tr><td><div style='display:grid'>{}</div></td></tr></table>", items(0..9));
    let printed = print("below_a_header", PAGE, &body).words(9);
    assert_eq!(on_page(&printed, 0), (0..7).collect::<Vec<_>>());
}

#[test]
fn a_table_in_a_cell_is_split_between_its_rows_and_repeats_its_header() {
    let rows: String = (0..14).map(|number| format!("<tr><td>{}</td></tr>", word(number))).collect();
    let inner = format!("<table><thead><tr><th style='background:#0f0'>H</th></tr></thead>{rows}</table>");
    let printed = print("nested", PAGE, &format!("<table><tr><td>{inner}</td><td>{}</td></tr></table>", lines(14..18)));
    let words = printed.words(18);
    assert_eq!(on_page(&words, 0), (0..9).chain(14..18).collect::<Vec<_>>());
    let headers = printed.rects([0, 255, 0]);
    assert_eq!(headers.iter().map(|&(page, _, y, ..)| (page, y)).collect::<Vec<_>>(), [(0, 20.0), (1, 20.0)]);
}

#[test]
fn a_container_with_columns_in_a_cell_goes_on_over_the_pages() {
    let cells = format!("<td style='width:200px'><div style='columns:2;column-gap:0'>{}</div></td><td>{}</td>", words(0..90), lines(90..95));
    let body = format!("<p>Text</p><table style='table-layout:fixed'><tr>{cells}</tr></table>");
    let printed = print("columns", PAGE, &body).words(95);
    // both columns of the first page are full
    let first = on_page(&printed[..90], 0);
    let columns: std::collections::BTreeSet<i64> = first.iter().map(|&number| (printed[number].x - 20.0) as i64 / 100).collect();
    assert_eq!(columns.into_iter().collect::<Vec<_>>(), [0, 1]);
    assert!(first.len() < 90 && first.iter().enumerate().all(|(index, &number)| index == number));
}

#[test]
fn a_footnote_of_a_cell_is_on_the_page_of_its_call() {
    let note = |number: usize| format!("<span style='float:footnote'>{}</span>", word(number));
    let cell = format!("{}{}<br>{}{}", lines(0..4), note(40), lines(4..16), note(41));
    let printed = print("footnotes", PAGE, &format!("<table><tr><td>{cell}</td><td>{}</td></tr></table>", lines(16..40))).words(42);
    assert_eq!((printed[3].page, printed[40].page), (0, 0));
    assert_eq!((printed[15].page, printed[41].page), (1, 1));
    // (the notes are below everything else on their pages)
    for note in [40, 41] {
        let above = printed.iter().filter(|word| word.page == printed[note].page).map(|word| word.y).fold(0.0, f64::max);
        assert_eq!(above, printed[note].y);
    }

    // a row that calls for none ends above the ones that are on the page already
    let style = "@page{size:300px 400px;margin:20px}";
    let table = format!("<table><tr><td>{}{}</td></tr><tr><td>{}</td></tr></table>", lines(0..10), note(50), lines(10..50));
    let printed = print("notes_ahead", style, &table).words(51);
    assert_eq!(on_page(&printed, 0), (0..21).chain([50]).collect::<Vec<_>>());
}

#[test]
fn a_float_in_a_cell_is_beside_the_lines_on_its_page_only() {
    let float = format!("<div style='float:left;width:60px;height:32px'>{}</div>", word(0));
    let cell = format!("{}{float}<p>{}</p>", "<div style='height:128px'></div>", words(1..60));
    let printed = print("float", PAGE, &format!("<table><tr><td>{cell}</td></tr></table>")).words(60);
    assert_eq!(printed[0].page, 0);
    let starts = |page| on_page(&printed, page).iter().filter(|&&number| number > 0).map(|&number| printed[number].x).fold(f64::MAX, f64::min);
    assert_eq!((starts(0), starts(1)), (80.0, 20.0));
}

#[test]
fn the_columns_of_a_table_are_as_wide_on_every_page() {
    // (a box in a line, and the widths of the columns in percent and in a table with a fixed layout, were measured from
    // what the layout before had made of them)
    let block = |number: usize| word(number).replace("style='", "style='display:inline-block;padding:0 20px;");
    let cells = format!("<td style='width:30%'>{} {}</td><td>{}</td>", block(0), words(1..60), words(60..90));
    let second = format!("<td>{}</td><td>{}</td>", words(90..92), words(92..94));
    for (name, table) in [("auto", ""), ("fixed", "table-layout:fixed"), ("shrunk", "width:auto")] {
        let printed = print(&format!("tracks_{name}"), PAGE, &format!("<table style='{table}'><tr>{cells}</tr><tr>{second}</tr></table>")).words(94);
        assert!(printed[90].page > 0);
        assert_eq!(printed[60].x, printed[92].x, "{name}: the second column is where it was on the first page");
    }

    // in a table in a cell, too, where they are measured to find the width of the cell: the lines of the pages are as high
    // as the ones that the pages were chosen with
    let text = |numbers: std::ops::Range<usize>| numbers.map(|number| format!("w{number:04}")).collect::<Vec<_>>().join(" ");
    let small = "body{font:12px/16px serif}p{margin:0 0 6px}table{width:auto;border-spacing:2px}td{padding:2px 4px;border:1px solid #888}";
    let inner = format!("<table><tr><td>{}</td></tr><tr><td><table style='width:100%;table-layout:fixed'><tr><td></td></tr></table></td></tr></table>", text(0..7));
    let columns = format!("<table><tr><td></td></tr><tr><td>w</td><td>{}</td></tr><tr><td>{inner}<p>{}</p></td></tr></table>", text(7..16), text(16..49));
    let atom = format!("<p>w0000<span style='display:inline-block'>{}</span> {}</p><p>w</p>", text(0..2), text(2..18));
    let inner = format!("<table><tr><td>{}</td><td><p>{}</p>{atom}</td></tr></table>", text(18..22), text(22..28));
    let cells = format!("<td>w</td><td><p style='padding:9px'>{}</p>{inner}</td>", text(28..35));
    let atoms = format!("<table><tr><td>{}</td></tr><tr>{cells}</tr></table>", text(35..72));
    for (name, page, table) in [
        ("columns", "@page{size:500px 320px;margin:20px}@page:first{margin-right:120px}", columns),
        ("atoms", "@page{size:500px 400px;margin:20px}", atoms),
    ] {
        let printed = print(&format!("tracks_{name}"), &format!("{page}{small}"), &table);
        assert!(!printed.warnings.contains("the paginator counted"), "{name}: {}", printed.warnings);
    }
}

#[test]
fn a_row_that_the_lowest_page_has_no_room_for_is_split() {
    // (15 lines are less than half of the first page, and more than the pages behind it are high: only a row of up to
    // half a page is one box)
    let style = "@page{size:540px 260px;margin:20px}@page:first{size:540px 540px}";
    let body = format!("<p>{}</p><table style='break-before:page'><tr><td>{}</td></tr></table>", word(0), lines(1..16));
    let printed = print("lowest", style, &body).words(16);
    assert_eq!(on_page(&printed, 2), [14, 15]);
}

#[test]
fn a_page_has_room_for_the_edge_below_the_last_row() {
    // (the margin below the last paragraph is cut off, and the spacing below the row is not)
    let style = format!("{PAGE}p{{margin:0 0 6px}}table{{border-spacing:4px}}");
    for count in 5..24 {
        let table = |numbers| format!("<table><tr><td><p>{}</p></td></tr></table>", lines(numbers));
        print(&format!("edge_{count}"), &style, &table(0..count)).words(count);
        print(&format!("edge_{count}_in_columns"), &style, &format!("<div style='columns:2'>{}</div>", table(0..count))).words(count);
    }
}

/// Documents that look random, with numbered words.
struct Random {
    state: u64,
    /// The number of words so far.
    count: usize,
}

impl Random {
    /// (SplitMix64)
    fn below(&mut self, bound: usize) -> usize {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) % bound as u64) as usize
    }

    /// Up to `most` words.
    fn words(&mut self, most: usize) -> String {
        let from = self.count;
        self.count += 1 + self.below(most);
        words(from..self.count)
    }

    /// The content of a cell that is in `depth` other ones.
    fn content(&mut self, depth: usize) -> String {
        let mut html = String::new();
        for _ in 0..1 + self.below(4) {
            html += &match self.below(if depth == 2 { 6 } else { 7 }) {
                0..2 => format!("<p style='margin-bottom:6px'>{}</p>", self.words(40)),
                2 => format!("<ul style='margin:0;padding-left:14px'><li>{}<li>{}<li>{}</ul>", self.words(9), self.words(2), self.words(20)),
                3 => format!("<h4 style='break-after:avoid'>{}</h4><p>{}</p>", self.words(2), self.words(20)),
                4 => format!("<p style='break-inside:avoid;padding:5px'>{}</p>", self.words(12)),
                5 => format!("<div style='border:3px solid'><p>{}</p>{}</div>", self.words(60), self.words(3)),
                _ => self.table(depth + 1),
            };
        }
        html
    }

    fn table(&mut self, depth: usize) -> String {
        let (columns, spacing) = (1 + self.below(3), [0, 4][self.below(2)]);
        let mut html = format!("<table style='border-spacing:{spacing}px'>");
        for _ in 0..1 + self.below(if depth == 0 { 5 } else { 3 }) {
            html += "<tr>";
            for _ in 0..columns {
                let align = ["top", "middle", "bottom"][self.below(3)];
                html += &format!("<td style='vertical-align:{align};border:1px solid'>{}</td>", self.content(depth));
            }
            html += "</tr>";
        }
        html + "</table>"
    }
}

/// Whatever is in the cells, and however high and wide the pages are, no word is lost and none is on two pages.
#[test]
fn every_word_of_random_rows_is_printed_once() {
    let seeds: Vec<u64> = (0..24).collect();
    common::par_map(&seeds, |&seed| {
        let mut random = Random { state: seed, count: 0 };
        let (width, height, margin) = (420 + 60 * random.below(3), 260 + 40 * random.below(4), 20 + 50 * random.below(2));
        let style = format!("@page{{size:{width}px {height}px;margin:20px}}@page:left{{margin-left:{margin}px}}td{{padding:2px 4px}}");
        let body = format!("<p>Text</p>{}<p>Text</p>{}", random.table(0), random.table(0));
        print(&format!("random_{seed}"), &style, &body).words(random.count);
    });
}
