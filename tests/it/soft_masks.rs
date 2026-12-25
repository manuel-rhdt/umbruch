//! Soft masks in the PDF are written for the viewer of Safari on iOS too, which loses what a mask
//! has at negative coordinates, and misplaces a mask that is set inside of a form that is moved.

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

fn assert_no_negative_coordinates(pdf: &str, masks: usize) {
    let boxes = mask_boxes(pdf);
    assert_eq!(boxes.len(), masks, "{pdf}");
    for [left, bottom, right, top] in boxes {
        assert!(left >= 0.0 && bottom >= 0.0 && right > left && top > bottom, "{left} {bottom} {right} {top}");
    }
}

fn forms(pdf: &str) -> usize {
    pdf.matches("/Subtype /Form").count()
}

const MASK: &str = "<svg width=60 height=40><mask id=m><circle cx=30 cy=20 r=15 fill='#fff'/></mask>\
                    <rect width=60 height=40 fill=red mask='url(#m)'/></svg>";

#[test]
fn masks_have_no_negative_coordinates() {
    assert_no_negative_coordinates(&run("shadow", "<div style=\"height:50px;box-shadow:0 0 20px #0008\"></div>"), 1);
    // (the mask of an SVG is larger than what it is for, by a tenth on every side)
    assert_no_negative_coordinates(&run("svg", MASK), 1);
    let beyond_the_page = "<div style=\"margin:-90px;height:500px;background:linear-gradient(red,transparent)\"></div>";
    assert_no_negative_coordinates(&run("gradient", beyond_the_page), 1);
}

#[test]
fn an_svg_with_a_soft_mask_is_not_a_form() {
    let pdf = run("inline", MASK);
    assert_eq!(forms(&pdf), 1, "only the mask is a form: {pdf}");
    let gradient = |opacity: &str| {
        format!(
            "<svg width=60 height=40><linearGradient id=g><stop stop-color=red /><stop offset=1 stop-opacity='{opacity}'/>\
             </linearGradient><rect width=60 height=40 fill='url(#g)'/></svg>"
        )
    };
    let pdf = run("inline_gradient", &gradient("0"));
    assert_eq!((forms(&pdf), mask_boxes(&pdf).len()), (1, 1), "{pdf}");
    // an SVG without a mask still is one
    let pdf = run("form", &gradient("1"));
    assert_eq!((forms(&pdf), mask_boxes(&pdf).len()), (1, 0), "{pdf}");
}

/// The matrix of the first pattern, which is relative to the page, or to the form that the pattern is
/// painted in.
fn pattern_matrix(pdf: &str) -> Vec<f64> {
    let pattern = pdf.split("endobj").find(|object| object.contains("/PatternType 1")).expect("a pattern");
    let numbers = pattern.split("/Matrix [").nth(1).unwrap().split(']').next().unwrap();
    numbers.split_whitespace().map(|number| number.parse().unwrap()).collect()
}

#[test]
fn a_pattern_in_an_svg_with_a_soft_mask_is_where_the_svg_is() {
    let svg = |mask: &str| {
        format!(
            "<svg width=60 height=40><mask id=m><rect width=60 height=40 fill='#fff'/></mask>\
             <pattern id=p width=10 height=10 patternUnits=userSpaceOnUse><circle cx=5 cy=5 r=4 /></pattern>\
             <rect width=5 height=5 {mask}/><rect width=60 height=40 fill='url(#p)'/></svg>"
        )
    };
    let (form, inline) =
        (pattern_matrix(&run("pattern_form", &svg(""))), pattern_matrix(&run("pattern_inline", &svg("mask='url(#m)'"))));
    assert_eq!(form[..5], [1.0, 0.0, 0.0, 1.0, 0.0]);
    // in the page: the first tile, which is 10px high, is in the corner of the SVG at (60px, 60px)
    // from the top left of the page of 400px
    assert_eq!(inline, [1.0, 0.0, 0.0, 1.0, 45.0, (400.0 - 60.0 - 10.0) * 0.75], "{form:?}");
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
