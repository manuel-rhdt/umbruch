//! Soft masks in the PDF are written for the viewer of Safari on iOS too, which only has what a mask
//! has between 0 and the size of the page, and misplaces a mask that is set in some places inside of
//! the page.

use crate::common;
use assert_cmd::prelude::*;

fn run(name: &str, body: &str) -> String {
    let dir = common::tmp_dir(module_path!());
    let (input, output) = (dir.join(format!("{name}.html")), dir.join(format!("{name}.pdf")));
    let html = format!(
        "<!doctype html><html lang=en><title>t</title><style>@page{{size:400px 400px;margin:0}}\
         body{{margin:60px}}</style>{body}"
    );
    std::fs::write(&input, html).unwrap();
    common::umbruch().unwrap().args(["--no-compression", "--no-system-fonts"]).arg(&input).arg(&output).assert().success();
    String::from_utf8_lossy(&common::expand_object_streams(&std::fs::read(output).unwrap())).into_owned()
}

/// The bounding boxes of the forms that are painted in gray, which are the luminosity masks.
fn mask_boxes(pdf: &str) -> Vec<[f64; 4]> {
    pdf.split("endobj")
        .filter(|object| object.contains("/Subtype /Form") && object.contains("/CS /DeviceGray"))
        .map(|object| {
            let numbers = object.split("/BBox [").nth(1).and_then(|rest| rest.split(']').next()).expect("a form has a /BBox");
            let numbers: Vec<f64> = numbers.split_whitespace().map(|number| number.parse().unwrap()).collect();
            numbers.try_into().unwrap()
        })
        .collect()
}

/// Checks that there are `masks` masks, and that they start at the origin and are small.
fn assert_near_the_origin(pdf: &str, masks: usize) {
    let boxes = mask_boxes(pdf);
    assert_eq!(boxes.len(), masks, "{pdf}");
    for [left, bottom, right, top] in boxes {
        assert!((0.0..1.0).contains(&left) && (0.0..1.0).contains(&bottom), "{left} {bottom} {right} {top}");
        assert!(right > left && top > bottom && right.max(top) <= 50.0, "{left} {bottom} {right} {top}");
    }
}

fn forms(pdf: &str) -> usize {
    pdf.matches("/Subtype /Form").count()
}

const MASK: &str = "<svg width=60 height=40><mask id=m><circle cx=30 cy=20 r=15 fill='#fff'/></mask>\
                    <rect width=60 height=40 fill=red mask='url(#m)'/></svg>";

#[test]
fn masks_are_small_and_at_the_origin() {
    assert_near_the_origin(&run("shadow", "<div style=\"height:50px;box-shadow:0 0 20px #0008\"></div>"), 1);
    // (the mask of an SVG is larger than what it is for, by a tenth on every side)
    assert_near_the_origin(&run("svg", MASK), 1);
    let beyond_the_page = "<div style=\"margin:-90px;height:500px;background:linear-gradient(red,transparent)\"></div>";
    // (the box is on two pages, and each has a mask)
    assert_near_the_origin(&run("gradient", beyond_the_page), 2);
    let large = MASK.replace("width=60 height=40>", "width=60 height=40 viewBox='0 0 60 40'>").replace("<svg", "<svg id=s");
    assert_near_the_origin(&run("large", &format!("<style>#s{{width:6000px;height:4000px;zoom:.01}}</style>{large}")), 1);
}

#[test]
fn a_scaled_mask_is_undone_exactly() {
    let pdf = run("scale", "<div style=\"height:200px;background:linear-gradient(red,transparent)\"></div>");
    let content = pdf.split_whitespace().collect::<Vec<_>>().join(" ");
    // the box is 210pt wide, which is 42 units in the mask, and its lower left corner is at (45pt, 105pt)
    assert!(content.contains("5 0 0 5 45 105 cm /GS0 gs 0.2 0 0 0.2 0 0 cm 1 0 0 1 -45 -105 cm"), "{pdf}");
    assert_eq!(mask_boxes(&pdf), [[0.0, 0.0, 42.0, 30.0]]);
}

/// The number of forms that are transparency groups, without those of masks.
fn groups(pdf: &str) -> usize {
    pdf.split("endobj")
        .filter(|object| object.contains("/Subtype /Form") && object.contains("/S /Transparency") && !object.contains("/CS /DeviceGray"))
        .count()
}

#[test]
fn an_svg_with_a_soft_mask_is_a_transparency_group() {
    let gradient = |opacity: &str| {
        format!(
            "<svg width=60 height=40><linearGradient id=g><stop stop-color=red /><stop offset=1 stop-opacity='{opacity}'/>\
             </linearGradient><rect width=60 height=40 fill='url(#g)'/></svg>"
        )
    };
    for (name, svg) in [("group", MASK.to_owned()), ("group_gradient", gradient("0"))] {
        let pdf = run(name, &svg);
        assert_eq!((forms(&pdf), mask_boxes(&pdf).len(), groups(&pdf)), (2, 1, 1), "{pdf}");
        assert!(!pdf.contains("/CS /DeviceRGB"), "it takes the colours of the page: {pdf}");
    }
    let pdf = run("no_group", &gradient("1"));
    assert_eq!((forms(&pdf), mask_boxes(&pdf).len(), groups(&pdf)), (1, 0, 0), "{pdf}");
}

#[test]
fn an_svg_image_with_a_soft_mask_is_in_the_file_once() {
    let image = "<img alt=a src=\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='60' height='40'>\
                 <mask id='m'><circle cx='30' cy='20' r='15' fill='white'/></mask>\
                 <rect width='60' height='40' fill='red' mask='url(%23m)'/></svg>\">";
    let once = run("image_once", image);
    assert_eq!((forms(&once), groups(&once)), (2, 1), "{once}");
    let pdf = run("image_twice", &format!("{image}{image}"));
    assert_eq!((forms(&pdf), groups(&pdf)), (2, 1), "{pdf}");
}

#[test]
fn a_repeated_gradient_has_its_soft_mask_in_a_form() {
    let tiles = |color: &str| format!("<div style=\"height:40px;background:linear-gradient(90deg,red,{color}) 0 0/20px 20px\"></div>");
    let cell = |pdf: &str| pdf.split("endobj").find(|object| object.contains("/PatternType 1")).expect("a pattern").to_owned();
    let pdf = run("tiles_mask", &tiles("transparent"));
    assert_eq!((forms(&pdf), mask_boxes(&pdf).len()), (2, 1), "{pdf}");
    assert!(cell(&pdf).contains(" Do") && !cell(&pdf).contains(" gs"), "{}", cell(&pdf));
    let pdf = run("tiles_opaque", &tiles("blue"));
    assert_eq!(forms(&pdf), 0, "{pdf}");
}

#[cfg(feature = "embedded-fonts")]
#[test]
fn the_masks_of_emoji_are_small_and_at_the_origin() {
    let pdf = run("emoji", "<p>&#x1F525;&#x1F30D;&#x1F351;</p>");
    let masks = mask_boxes(&pdf).len();
    assert!(masks >= 3, "{masks}");
    assert_near_the_origin(&pdf, masks);
}

#[test]
fn an_svg_with_a_soft_mask_and_a_blend_mode_is_painted_in_place() {
    // Safari does not blend a group with what is behind it
    let svg = |blend: &str, mask: &str| {
        format!(
            "<svg width=60 height=40><mask id=m><rect width=60 height=40 fill='#fff'/></mask>\
             <pattern id=p width=10 height=10 patternUnits=userSpaceOnUse><circle cx=5 cy=5 r=4 /></pattern>\
             <rect width=5 height=5 {mask}/><rect width=9 height=9 style='mix-blend-mode:{blend}'/>\
             <rect width=60 height=40 fill='url(#p)'/></svg>"
        )
    };
    let form = run("blend_form", &svg("multiply", ""));
    assert_eq!((groups(&form), pattern_matrix(&form)[..5].to_vec()), (1, vec![1.0, 0.0, 0.0, 1.0, 0.0]), "only what is blended is a group");
    let masked = run("blend_no_mode", &svg("normal", "mask='url(#m)'"));
    assert_eq!((forms(&masked), groups(&masked)), (3, 1), "the SVG, its mask and the tile of the pattern: {masked}");
    let pdf = run("blend_in_place", &svg("multiply", "mask='url(#m)'"));
    assert_eq!((forms(&pdf), groups(&pdf), mask_boxes(&pdf).len()), (3, 1, 1), "what is blended, the mask and the tile: {pdf}");
    // in the page: the first tile of the pattern, which is 10px high, is in the corner of the SVG at
    // (60px, 60px) from the top left of the page of 400px
    assert_eq!(pattern_matrix(&pdf), [1.0, 0.0, 0.0, 1.0, 45.0, (400.0 - 60.0 - 10.0) * 0.75]);
}

/// The matrix of the first pattern, which is relative to the page, or to the form that the pattern is
/// painted in.
fn pattern_matrix(pdf: &str) -> Vec<f64> {
    let pattern = pdf.split("endobj").find(|object| object.contains("/PatternType 1")).expect("a pattern");
    let numbers = pattern.split("/Matrix [").nth(1).unwrap().split(']').next().unwrap();
    numbers.split_whitespace().map(|number| number.parse().unwrap()).collect()
}

#[test]
fn a_repeated_gradient_has_the_transform_of_its_box() {
    let div = |style: &str| {
        format!("<div style=\"width:60px;height:40px;background:linear-gradient(90deg,red,blue) 0 0/20px 20px;{style}\"></div>")
    };
    let upright = pattern_matrix(&run("tiles", &div("")));
    assert_eq!(upright[..4], [1.0, 0.0, 0.0, 1.0]);
    let rotated = pattern_matrix(&run("rotated_tiles", &div("transform:rotate(90deg)")));
    for (value, expected) in rotated.iter().zip([0.0, -1.0, 1.0, 0.0]) {
        assert!((value - expected).abs() < 1e-5, "{rotated:?}");
    }
    // the tiles start at the same corner of the box: (60px, 60px) from the top left of the page,
    // turned around the center of the box
    let [_, _, c, d, e, f] = rotated[..] else { panic!("{rotated:?}") };
    let (x, y) = (c * 15.0 + e, d * 15.0 + f);
    // (90, 80) is the center, so the corner at (60, 60) goes to (110, 50)
    assert!((x - 110.0 * 0.75).abs() < 0.02 && (y - (400.0 - 50.0) * 0.75).abs() < 0.02, "{x} {y}: {rotated:?}");
}
