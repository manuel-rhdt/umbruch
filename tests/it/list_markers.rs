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
