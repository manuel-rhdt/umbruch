//! Pages inherit from the root element, and their margin boxes from them.
//! https://www.w3.org/TR/css-page-3/#page-property-list

#![cfg(feature = "png-output")]

use crate::fixed_boxes::paint;

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const LIME: [u8; 4] = [0, 255, 0, 255];
const NOTHING: [u8; 4] = [0; 4];

/// The color and the size of a header that is one `em` wide and high, on every page. (It is next to the content area: a
/// header that has a height gives up the margin on the outside.)
fn headers(css: &str) -> Vec<([u8; 4], u32)> {
    let css = format!(
        "@page {{ size: 100px 100px; margin: 40px; @top-left {{ content: 'x'; width: 1em; height: 1em; margin: 0; background: currentcolor }} }}
         {css}"
    );
    let pages = paint(&css, "<div class=page></div><p>x");
    (0..pages.0.len())
        .map(|page| {
            let color = pages.pixel(page, 40, 39);
            let end = |pixel: &dyn Fn(u32) -> [u8; 4]| (0..40).find(|&at| pixel(at) == NOTHING).unwrap_or(40);
            let (width, height) = (end(&|x| pages.pixel(page, 40 + x, 39)), end(&|y| pages.pixel(page, 40, 39 - y)));
            assert_eq!(width, height);
            (color, width)
        })
        .collect()
}

#[test]
fn margin_boxes_inherit_from_the_page_and_the_page_from_the_root() {
    let black = [0, 0, 0, 255];
    assert_eq!(headers(""), [(black, 16); 2]);
    assert_eq!(headers("html { color: red; font-size: 20px }"), [(RED, 20); 2]);
    // (nothing is inherited from the body)
    assert_eq!(headers("body { color: red; font-size: 20px }"), [(black, 16); 2]);
    // the styles of the page and of the margin box
    assert_eq!(headers("html { color: red; font-size: 20px } @page { color: blue; font-size: 1.5em }"), [(BLUE, 30); 2]);
    assert_eq!(headers("html { color: red } @page { color: blue } @page { @top-left { color: lime; font-size: 2rem } }"), [(LIME, 32); 2]);
    // what a page has for itself
    assert_eq!(headers("html { color: red } @page :first { color: blue; font-size: 24px }"), [(BLUE, 24), (RED, 16)]);
}

#[test]
fn a_margin_box_can_ask_for_values_that_are_not_inherited() {
    let pages = paint(
        "@page { size: 100px 100px; margin: 40px; padding-left: 7px }
         @page { @top-left { content: 'x'; color: transparent; background: lime; width: 0; height: 5px; margin: 0; padding-left: inherit } }",
        "x",
    );
    assert_eq!((pages.pixel(0, 46, 37), pages.pixel(0, 47, 37)), (LIME, NOTHING));
}

#[test]
fn page_margins_are_in_the_units_of_the_root() {
    // the margins are 20px and 30px, and the box is as high as the area of the page
    let css = "html { font-size: 10px } @page { size: 100px 100px; margin: 2em 3rem; font-size: 1em } .all { height: 100vh; background: red }";
    let pages = paint(css, "<div class=all></div>");
    assert_eq!(pages.0.len(), 1);
    for (x, y, color) in [(30, 20, RED), (69, 79, RED), (29, 50, NOTHING), (70, 50, NOTHING), (50, 19, NOTHING), (50, 80, NOTHING)] {
        assert_eq!(pages.pixel(0, x, y), color, "{x} {y}");
    }
    // with a font size of the page itself, which `rem` does not see
    let pages = paint(&format!("{css} @page {{ font-size: 15px }}"), "<div class=all></div>");
    for (x, y, color) in [(30, 30, RED), (69, 69, RED), (29, 50, NOTHING), (50, 29, NOTHING), (50, 70, NOTHING)] {
        assert_eq!(pages.pixel(0, x, y), color, "{x} {y}");
    }
}

#[test]
fn a_page_can_inherit_the_margins_of_the_root() {
    let pages = paint(
        "html { margin: 10px } @page { size: 100px 100px; margin: inherit } div { height: 10px; background: red }",
        "<div></div>",
    );
    // (the root has its own margin in the one of the page)
    for (x, y, color) in [(20, 20, RED), (79, 29, RED), (19, 25, NOTHING), (80, 25, NOTHING), (50, 19, NOTHING), (50, 30, NOTHING)] {
        assert_eq!(pages.pixel(0, x, y), color, "{x} {y}");
    }
}
