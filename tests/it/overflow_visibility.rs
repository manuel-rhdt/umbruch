#![cfg(feature = "png-output")]
//! `overflow` (the content is cut off at the padding box) and `visibility` (the box keeps its room
//! and paints nothing), checked on the pixels of the page.

use crate::common;
use assert_cmd::prelude::*;
use std::io::Cursor;

const SIZE: usize = 80;

struct Page(Vec<u8>);

impl Page {
    /// The colour of the pixel at (x, y) as `[r, g, b]`, composited on white.
    fn at(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * SIZE + x) * 4;
        let a = u32::from(self.0[i + 3]);
        let c = |k: usize| ((u32::from(self.0[i + k]) * a + 255 * (255 - a) + 127) / 255) as u8;
        [c(0), c(1), c(2)]
    }
    fn is(&self, x: usize, y: usize, color: [u8; 3]) -> bool {
        self.at(x, y).iter().zip(color).all(|(&a, b)| a.abs_diff(b) <= 8)
    }
    fn dark_pixels(&self) -> usize {
        (0..SIZE * SIZE).filter(|i| self.at(i % SIZE, i / SIZE).iter().all(|&c| c < 128)).count()
    }
}

const RED: [u8; 3] = [255, 0, 0];
const WHITE: [u8; 3] = [255, 255, 255];
const BLUE: [u8; 3] = [0, 0, 255];

fn render(name: &str, body: &str) -> Page {
    let input = common::tmp_dir(module_path!()).join(format!("{name}.html"));
    std::fs::write(
        &input,
        format!("<!doctype html><style>@page{{size:{SIZE}px {SIZE}px;margin:0}} body{{margin:0}}</style>{body}"),
    )
    .unwrap();
    let output = common::umbruch()
        .unwrap()
        .args(["--no-system-fonts", "--pages", "1", "--png-dpi", "96"])
        .arg(&input)
        .arg("-")
        .assert()
        .success();
    let mut reader = png::Decoder::new(Cursor::new(&output.get_output().stdout)).read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut pixels).unwrap();
    assert_eq!((frame.width as usize, frame.height as usize), (SIZE, SIZE));
    assert_eq!(frame.color_type, png::ColorType::Rgba);
    Page(pixels)
}

const BIG_RED: &str = "<div style=\"width:40px;height:40px;background:#f00\"></div>";

#[test]
fn overflow_visible_does_not_cut_off() {
    let p = render("visible", &format!("<div style=\"width:20px;height:20px\">{BIG_RED}</div>"));
    assert!(p.is(10, 10, RED) && p.is(30, 10, RED) && p.is(30, 30, RED));
}

#[test]
fn overflow_hidden_cuts_off_at_the_padding_box() {
    let p = render("hidden", &format!("<div style=\"width:20px;height:20px;overflow:hidden\">{BIG_RED}</div>"));
    assert!(p.is(10, 10, RED), "inside");
    assert!(p.is(30, 10, WHITE), "right of the box");
    assert!(p.is(10, 30, WHITE), "below the box");
    assert!(p.is(30, 30, WHITE));
}

#[test]
fn scroll_auto_and_clip_cut_off_too() {
    for value in ["scroll", "auto", "clip"] {
        let p = render(
            &format!("value_{value}"),
            &format!("<div style=\"width:20px;height:20px;overflow:{value}\">{BIG_RED}</div>"),
        );
        assert!(p.is(10, 10, RED) && p.is(30, 10, WHITE) && p.is(10, 30, WHITE), "overflow: {value}");
    }
}

#[test]
fn one_axis_that_scrolls_makes_the_other_visible_auto() {
    // `overflow-x: hidden` with `overflow-y: visible` computes to `hidden auto`: both cut off
    let p = render(
        "hidden_visible",
        &format!("<div style=\"width:20px;height:20px;overflow-x:hidden\">{BIG_RED}</div>"),
    );
    assert!(p.is(10, 10, RED) && p.is(30, 10, WHITE) && p.is(10, 30, WHITE));
}

#[test]
fn clip_with_visible_cuts_off_one_axis_only() {
    let p = render(
        "clip_visible",
        &format!("<div style=\"width:20px;height:20px;overflow-x:clip;overflow-y:visible\">{BIG_RED}</div>"),
    );
    assert!(p.is(10, 10, RED));
    assert!(p.is(30, 10, WHITE), "x is cut off");
    assert!(p.is(10, 30, RED), "y is not");
}

#[test]
fn the_overflow_shorthand_takes_one_or_two_values() {
    let p = render(
        "shorthand",
        &format!("<div style=\"width:20px;height:20px;overflow:hidden visible\">{BIG_RED}</div>"),
    );
    // `hidden visible` computes to `hidden auto`
    assert!(p.is(30, 10, WHITE) && p.is(10, 30, WHITE));
    let p = render(
        "shorthand_clip",
        &format!("<div style=\"width:20px;height:20px;overflow:visible clip\">{BIG_RED}</div>"),
    );
    assert!(p.is(30, 10, RED), "x is visible");
    assert!(p.is(10, 30, WHITE), "y is cut off");
}

#[test]
fn the_clip_is_the_padding_box_inside_of_the_border() {
    let p = render(
        "padding_box",
        &format!(
            "<div style=\"width:20px;height:20px;border:5px solid #00f;overflow:hidden\">{BIG_RED}</div>"
        ),
    );
    assert!(p.is(2, 2, BLUE), "the border is painted over");
    assert!(p.is(10, 10, RED), "the content is inside the padding box");
    assert!(p.is(28, 10, BLUE), "the right border");
    assert!(p.is(40, 10, WHITE));
    for (x, y) in [(6, 6), (23, 6), (6, 23), (23, 23)] {
        assert!(p.is(x, y, RED), "the content reaches the border at {x}, {y}");
    }
}

#[test]
fn what_overflows_into_the_padding_is_not_cut_off() {
    let p = render(
        "into_the_padding",
        &format!("<div style=\"width:20px;height:20px;padding:10px;border:5px solid #00f;overflow:hidden\">{BIG_RED}</div>"),
    );
    assert!(p.is(10, 10, WHITE), "the padding in front of the content");
    assert!(p.is(16, 16, RED) && p.is(43, 43, RED), "the content and the padding behind it");
    assert!(p.is(47, 20, BLUE), "the border is not painted over");
}

#[test]
fn the_clip_follows_the_rounded_corners() {
    let p = render(
        "rounded",
        &format!(
            "<div style=\"width:40px;height:40px;border-radius:20px;overflow:hidden\">{BIG_RED}</div>"
        ),
    );
    assert!(p.is(20, 20, RED));
    assert!(p.is(1, 1, WHITE), "the corner is cut off");
    assert!(p.is(38, 38, WHITE));
}

#[test]
fn an_absolutely_positioned_box_is_cut_off_by_its_containing_block_but_not_by_a_box_between() {
    // the containing block is the outer box (80 wide); the overflow is on the box in between
    let p = render(
        "abspos_escapes",
        "<div style=\"position:relative;width:60px;height:60px\">\
           <div style=\"width:20px;height:20px;overflow:hidden\">\
             <div style=\"position:absolute;left:0;top:0;width:40px;height:40px;background:#f00\"></div>\
           </div></div>",
    );
    assert!(p.is(30, 30, RED), "not cut off by the box between");
    // the positioned box with the overflow is the containing block: it cuts the box off
    let p = render(
        "abspos_clipped",
        "<div style=\"position:relative;width:20px;height:20px;overflow:hidden\">\
           <div style=\"position:absolute;left:0;top:0;width:40px;height:40px;background:#f00\"></div></div>",
    );
    assert!(p.is(10, 10, RED) && p.is(30, 30, WHITE));
}

#[test]
fn a_transformed_box_cuts_off_in_its_own_coordinates() {
    let p = render(
        "transformed",
        &format!(
            "<div style=\"width:20px;height:20px;overflow:hidden;transform:translate(30px,30px)\">{BIG_RED}</div>"
        ),
    );
    assert!(p.is(40, 40, RED));
    assert!(p.is(60, 40, WHITE) && p.is(40, 60, WHITE));
    assert!(p.is(10, 10, WHITE));
}

#[test]
fn the_overflow_of_the_root_and_of_body_cuts_off_nothing() {
    let p = render("root", "<style>html{overflow:hidden} body{overflow:hidden;width:20px;height:20px}</style>");
    assert!(p.is(1, 1, WHITE));
    let p = render(
        "body",
        &format!("<style>body{{overflow:hidden;height:10px}}</style>{BIG_RED}"),
    );
    // the overflow of body goes to the viewport, so body does not cut off its content
    assert!(p.is(10, 30, RED));
}

#[test]
fn a_scroll_container_flex_item_can_shrink_below_its_content() {
    let p = render(
        "flex_item",
        "<div style=\"display:flex;width:60px\">\
           <div style=\"flex:1;overflow:hidden;height:20px;background:#00f\"><div style=\"width:300px;height:10px;background:#f00\"></div></div>\
           <div style=\"flex:1;height:20px;background:#0f0\"></div></div>",
    );
    // both items are 30px wide: the first is cut off at 30 and the second starts there
    assert!(p.is(10, 5, RED) && p.is(25, 5, RED));
    assert!(p.is(40, 10, [0, 255, 0]), "the second item is next to the first");
}

#[test]
fn hidden_keeps_the_room_and_paints_nothing() {
    let p = render(
        "hidden_box",
        "<div style=\"visibility:hidden;width:20px;height:20px;background:#f00;border:2px solid #f00\"></div>\
         <div style=\"width:20px;height:20px;background:#00f\"></div>",
    );
    assert!(p.is(10, 10, WHITE), "nothing is painted");
    assert!(p.is(10, 34, BLUE), "the next box is below the room of the hidden one");
}

#[test]
fn collapse_is_hidden_outside_of_tables() {
    let p = render("collapse", "<div style=\"visibility:collapse;width:20px;height:20px;background:#f00\"></div>");
    assert!(p.is(10, 10, WHITE));
}

#[test]
fn a_descendant_can_be_visible_again() {
    let p = render(
        "visible_child",
        "<div style=\"visibility:hidden;width:40px;height:40px;background:#f00\">\
           <div style=\"visibility:visible;width:10px;height:10px;background:#00f\"></div></div>",
    );
    assert!(p.is(20, 20, WHITE));
    assert!(p.is(5, 5, BLUE));
}

#[test]
fn hidden_text_is_not_painted_but_takes_its_room() {
    let text = "<div style=\"font:40px sans-serif;color:#000;line-height:40px\">MMM</div>";
    let shown = render("text_shown", text);
    assert!(shown.dark_pixels() > 100);
    let hidden = render("text_hidden", &format!("<div style=\"visibility:hidden\">{text}</div>"));
    assert_eq!(hidden.dark_pixels(), 0);
    let moved = render("text_room", &format!("<div style=\"visibility:hidden\">{text}</div><div style=\"height:5px;background:#00f\"></div>"));
    assert!(moved.is(5, 42, BLUE), "the line is still there");
}

#[test]
fn hidden_images_and_borders_and_shadows_are_not_painted() {
    let svg = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'><rect width='10' height='10' fill='red'/></svg>";
    let p = render(
        "hidden_image",
        &format!(
            "<div style=\"visibility:hidden\"><img src=\"{svg}\" width=20 height=20>\
             <div style=\"width:10px;height:10px;border:5px solid #f00;box-shadow:5px 5px 0 #f00\"></div></div>"
        ),
    );
    assert!((0..SIZE).all(|y| (0..SIZE).all(|x| p.is(x, y, WHITE))));
}

#[test]
fn the_pdf_of_hidden_text_needs_no_transparency() {
    let dir = common::tmp_dir(module_path!());
    let input = dir.join("pdfa_hidden.html");
    std::fs::write(&input, "<!doctype html><html lang=en><title>t</title><p style=\"visibility:hidden\">hidden</p><p>shown</p>").unwrap();
    common::umbruch()
        .unwrap()
        .args(["--no-system-fonts", "--pdfa", "1b"])
        .arg(&input)
        .arg(dir.join("pdfa_hidden.pdf"))
        .assert()
        .success();
}
