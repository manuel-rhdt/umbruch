//! Where the markers of list items are painted.

#![cfg(feature = "png-output")]

use crate::fixed_boxes::{Pages, paint};

/// The first and the last column and row that something is painted in.
fn ink(pages: &Pages, page: usize) -> Option<[usize; 4]> {
    let (width, pixels) = &pages.0[page];
    let painted = pixels.chunks(4).enumerate().filter(|(_, pixel)| pixel[3] > 127).map(|(at, _)| (at % *width as usize, at / *width as usize));
    painted.fold(None, |ink, (x, y)| {
        let [left, right, top, bottom] = ink.unwrap_or([x, x, y, y]);
        Some([left.min(x), right.max(x), top.min(y), bottom.max(y)])
    })
}

/// A list on a page of 200 by 200 pixels, 100 pixels wide and high, with an item that has a line and nothing painted in it. The
/// marker is a square of 6 pixels, whose center is 11 pixels in front of the item and 6 pixels above the baseline.
const CSS: &str = "@page { size: 200px 200px; margin: 0 }
    ul { margin: 0; padding: 0; padding-inline-start: 40px; list-style: square; font: 20px/20px sans-serif; width: 60px }";
const LIST: &str = "<ul><li>&nbsp;</ul>";

#[test]
fn a_box_that_is_placed_separately_has_the_markers_of_its_lists() {
    let in_flow = ink(&paint(CSS, LIST), 0).unwrap();
    assert_eq!((in_flow[0], in_flow[1]), (26, 31));
    let places = [
        ("position: absolute; left: 0; top: 0", (0, 0)),
        ("position: absolute; left: 50px; top: 70px", (50, 70)),
        ("position: fixed; left: 50px; top: 70px", (50, 70)),
        ("position: relative; left: 50px; top: 70px", (50, 70)),
        ("display: inline-block; margin: 70px 0 0 50px", (50, 70)),
        ("display: inline-flex; margin: 70px 0 0 50px", (50, 70)),
        ("float: left; margin: 70px 0 0 50px", (50, 70)),
        // (from the box around it)
        ("position: absolute; left: 50px; top: 70px'><div style='position: absolute; left: 10px; top: 10px", (60, 80)),
        ("position: absolute; left: 50px; top: 70px'><div style='display: inline-block; margin: 10px 0 0 10px", (60, 80)),
    ];
    for (style, (x, y)) in places {
        let pages = paint(CSS, &format!("<div style='{style}'>{LIST}</div>"));
        let [left, right, top, bottom] = in_flow;
        assert_eq!(ink(&pages, 0), Some([left + x, right + x, top + y, bottom + y]), "{style}");
    }
}

#[test]
fn a_marker_is_beside_the_line_of_its_own_item() {
    // the first line in the item is the one of a box in it that is elsewhere on the page, or that is in the line of the item
    let in_flow = ink(&paint(CSS, LIST), 0);
    let absolute = "<b style='position: absolute; left: 100px; top: 100px'>&nbsp;</b>";
    for (outer, inner) in [("", absolute), ("position: absolute; left: 0; top: 0", absolute)] {
        let pages = paint(CSS, &format!("<div style='{outer}'><ul><li>{inner}&nbsp;</ul></div>"));
        assert_eq!(ink(&pages, 0), in_flow, "{outer}");
    }
}

#[test]
fn the_markers_of_vertical_lines_are_above_them() {
    // the lines run down, and start at the top or (from right to left) at the bottom
    let [_, _, top, _] = ink(&paint(CSS, LIST), 0).unwrap();
    for mode in ["vertical-rl", "vertical-lr"] {
        for (direction, along) in [("ltr", (26, 31)), ("rtl", (68, 73))] {
            let css = format!("{CSS} ul {{ writing-mode: {mode}; direction: {direction}; width: 20px; height: 60px }}");
            for outer in ["", "position: absolute; left: 0; top: 0", "display: inline-block; vertical-align: top"] {
                let pages = paint(&css, &format!("<div style='{outer}'>{LIST}</div>"));
                let [left, right, first, last] = ink(&pages, 0).unwrap_or_else(|| panic!("no marker: {mode} {direction} {outer}"));
                assert_eq!((first, last), along, "{mode} {direction} {outer}");
                // (the tops of the glyphs are at the right)
                assert_eq!((left, right), (20 - top - 6, 20 - top - 1), "{mode} {direction} {outer}");
            }
        }
    }
}

#[test]
fn the_text_of_a_marker_is_turned_with_a_vertical_line() {
    let ink_of = |mode: &str| {
        let css = format!("{CSS} ul {{ writing-mode: {mode}; list-style: decimal; width: 60px; height: 60px }}");
        ink(&paint(&css, LIST), 0).unwrap()
    };
    let [left, right, top, bottom] = ink_of("horizontal-tb");
    let turned = ink_of("vertical-lr");
    // from the start of the line on, and from its over side on
    let near = |a: usize, b: usize| a.abs_diff(b) <= 1;
    assert!(near(turned[2], left) && near(turned[3], right), "{turned:?}");
    assert!(near(19 - turned[1], top) && near(19 - turned[0], bottom), "{turned:?}");
}

/// How many markers are painted on a page that has nothing else on it, and the top of the first and the bottom of the last one.
fn squares(pages: &Pages, page: usize) -> (usize, Option<(usize, usize)>) {
    let painted = pages.0[page].1.chunks(4).filter(|pixel| pixel[3] > 127).count();
    assert_eq!(painted % 36, 0, "squares of 6 pixels");
    (painted / 36, ink(pages, page).map(|[_, _, top, bottom]| (top, bottom)))
}

#[test]
fn an_item_without_a_line_is_as_high_as_the_line_of_its_marker() {
    let (_, Some((top, bottom))) = squares(&paint(CSS, LIST), 0) else { panic!("no marker") };
    // (what is in the item, and how high the item is)
    let items = [
        ("", 20),
        (" ", 20),
        ("<span></span>", 20),
        ("<p style='margin: 0'></p>", 20),
        ("<div style='height: 5px'></div>", 20),
        ("<div style='height: 50px'></div>", 50),
        ("<canvas style='display: block' width=10 height=30></canvas>", 30),
        ("<table><tr><td></table>", 20),
        ("<div style='display: flex'></div>", 20),
        // (their lines are not lines of the item)
        ("<b style='position: absolute; left: 50px; top: 90px'>&nbsp;</b>", 20),
        ("<b style='float: right'>&nbsp;</b>", 20),
        ("<div style='writing-mode: vertical-rl; height: 50px'>&nbsp;</div>", 50),
    ];
    for (content, height) in items {
        for outer in ["", "position: absolute; left: 0; top: 0", "position: fixed; left: 0; top: 0", "display: inline-block; vertical-align: top", "display: flow-root"] {
            let pages = paint(CSS, &format!("<div style='{outer}'><ul><li>{content}<li>&nbsp;</ul></div>"));
            assert_eq!(squares(&pages, 0), (2, Some((top, bottom + height))), "{content} in {outer}");
        }
    }
    // in the styles of the item
    let styles = [
        ("height: 0", 0),
        ("height: 50px", 50),
        ("min-height: 5px", 20),
        ("min-height: 50px", 50),
        ("max-height: 10px", 10),
        ("padding-bottom: 7px", 27),
        ("padding-bottom: 7px; box-sizing: border-box", 27),
        ("margin-bottom: 7px", 27),
        ("line-height: 20px; font-size: 1px", 20),
    ];
    for (style, height) in styles {
        let pages = paint(CSS, &format!("<ul><li style='{style}'><li>&nbsp;</ul>"));
        assert_eq!(ink(&pages, 0).unwrap()[3], bottom + height, "{style}");
    }
    // without a marker, there is no line
    let pages = paint(CSS, "<ul><li style='list-style: none'><li>&nbsp;</ul>");
    assert_eq!(squares(&pages, 0), (1, Some((top, bottom))));
}

#[test]
fn items_without_lines_go_on_on_the_next_page() {
    // (ten items fit on a page, and none is cut)
    for (size, on_pages) in [(200, [10, 5]), (190, [9, 6])] {
        let css = format!("{CSS} @page {{ size: 200px {size}px }}");
        let pages = paint(&css, &format!("<ul>{}</ul>", "<li></li>".repeat(15)));
        assert_eq!(pages.0.len(), 2);
        assert_eq!([0, 1].map(|page| squares(&pages, page).0), on_pages, "{size}");
    }
}

#[test]
fn the_markers_of_items_in_each_other_are_on_one_line() {
    let (_, Some(line)) = squares(&paint(CSS, LIST), 0) else { panic!("no marker") };
    let below = |(top, bottom): (usize, usize), by: usize| Some((top + by, bottom + by));
    // the square of the outer item is on the line of the first inner one, whether that has text or not
    for inner in ["<li>", "<li>&nbsp;", "<li><li>&nbsp;", "<li><ul><li></ul>"] {
        let count = 1 + inner.matches("<li>").count();
        let pages = paint(CSS, &format!("<ul><li><div style='height: 30px'></div><ul>{inner}</ul></ul>"));
        let (found, Some((top, bottom))) = squares(&pages, 0) else { panic!("no marker") };
        assert_eq!(found, count, "{inner}");
        assert_eq!(Some(top), below(line, 30).map(|(top, _)| top), "{inner}");
        let last = if inner == "<li><li>&nbsp;" { 50 } else { 30 };
        assert_eq!(Some(bottom), below(line, last).map(|(_, bottom)| bottom), "{inner}");
    }
}

#[test]
fn the_markers_of_vertical_items_without_lines_are_above_them() {
    for (mode, first, second) in [("vertical-rl", 80, 60), ("vertical-lr", 0, 20)] {
        let css = format!("{CSS} ul {{ writing-mode: {mode}; width: 100px; height: 60px }}");
        let with_text = paint(&css, "<ul><li>&nbsp;<li>&nbsp;</ul>");
        assert!(paint(&css, "<ul><li><li></ul>").0 == with_text.0, "{mode}");
        let [left, right, ..] = ink(&with_text, 0).unwrap();
        assert!(left >= first.min(second) && right < first.max(second) + 20, "{mode}: {left} to {right}");
    }
}

#[test]
fn a_replaced_element_has_no_marker() {
    let pages = paint(CSS, "<canvas style='display: list-item' width=10 height=10></canvas><p>&nbsp;</p>");
    assert_eq!(ink(&pages, 0), None);
}

#[test]
fn a_marker_is_outside_of_the_border_and_the_padding_of_its_item() {
    let [left, right, top, bottom] = ink(&paint(CSS, LIST), 0).unwrap();
    for content in ["&nbsp;", ""] {
        // (from right to left, the list ends at 100 pixels, and the marker is on the other side)
        for (direction, padding, border, columns) in [("ltr", "3px 0 0 8px", "4px 0 0 5px", (left, right)), ("rtl", "3px 8px 0 0", "4px 5px 0 0", (99 - right, 99 - left))] {
            let item = format!("<ul dir={direction}><li style='padding: {padding}; border: solid transparent; border-width: {border}'>{content}</ul>");
            assert_eq!(ink(&paint(CSS, &item), 0), Some([columns.0, columns.1, top + 7, bottom + 7]), "{content} {direction}");
        }
    }
}
