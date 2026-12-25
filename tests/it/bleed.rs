//! `bleed` and `marks` of `@page`: the page is painted beyond its edges, on a sheet that is larger than it, and the
//! boxes of the PDF say where it is cut.

use crate::common;

use assert_cmd::prelude::*;
use std::path::PathBuf;

fn run(name: &str, html: &str, args: &[&str], output: &str) -> PathBuf {
    let dir = crate::cmyk::directory(&format!("bleed_{name}"));
    let (input, output) = (dir.join("index.html"), dir.join(output));
    std::fs::write(&input, format!("<!doctype html><html lang=en><title>T</title>{html}")).unwrap();
    let result = common::umbruch().unwrap().arg("--no-system-fonts").args(args).arg(&input).arg(&output).output().unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    output
}

fn render(name: &str, html: &str, args: &[&str]) -> String {
    String::from_utf8_lossy(&common::expand_object_streams(&std::fs::read(run(name, html, &[&["--no-compression"], args].concat(), "out.pdf")).unwrap())).into_owned()
}

/// The box `name` of every page, or `None` for a page without one.
fn boxes(pdf: &str, name: &str) -> Vec<Option<[f64; 4]>> {
    pdf.split("/Type /Page\n")
        .skip(1)
        .map(|page| page.split("endobj").next().unwrap())
        // (the artifact of the marks has the type `Page` too)
        .filter(|page| page.contains("/MediaBox"))
        .map(|page| {
            let numbers = page.split(&format!("/{name} [")).nth(1)?.split(']').next().unwrap();
            Some(numbers.split_whitespace().map(|number| number.parse().unwrap()).collect::<Vec<f64>>().try_into().unwrap())
        })
        .collect()
}

#[track_caller]
fn assert_box(pdf: &str, name: &str, page: usize, expected: [f64; 4]) {
    let found = boxes(pdf, name)[page].unwrap_or_else(|| panic!("page {page} has no {name}"));
    assert!(found.iter().zip(expected).all(|(a, b)| (a - b).abs() < 0.011), "{name} of page {page}: {found:?} instead of {expected:?}");
}

const PAGE: [f64; 4] = [0.0, 0.0, 300.0, 150.0];

/// The page with a margin.
fn around(margin: f64) -> [f64; 4] {
    [-margin, -margin, 300.0 + margin, 150.0 + margin]
}

#[test]
fn a_page_without_bleed_and_marks_is_the_sheet() {
    for (name, css) in [("none", ""), ("negative", "bleed: -9pt; marks: none"), ("cross", "marks: cross crop cross"), ("percent", "bleed: 3%")] {
        let pdf = render(name, &format!("<style>@page {{ size: 300pt 150pt; {css} }}</style>x"), &[]);
        assert_box(&pdf, "MediaBox", 0, PAGE);
        assert_eq!((boxes(&pdf, "TrimBox"), boxes(&pdf, "BleedBox")), (vec![None], vec![None]), "{css}");
        assert!(!pdf.contains("/Separation"));
    }
}

#[test]
fn the_sheet_is_larger_by_the_bleed() {
    let pdf = render("only", "<style>@page { size: 300pt 150pt; bleed: 9pt; background: red } body { background: rgb(0 255 0 / 0.5) }</style>x", &[]);
    assert_box(&pdf, "MediaBox", 0, around(9.0));
    assert_box(&pdf, "BleedBox", 0, around(9.0));
    assert_box(&pdf, "TrimBox", 0, PAGE);
    // both backgrounds are painted into the bleed
    assert_eq!(pdf.matches("-9 -9 318 168 re").count(), 2);
    assert!(!pdf.contains("/Separation"));
}

#[test]
fn the_bleed_is_not_less_than_what_was_asked_for() {
    // (3 mm is 8.504 points, and the layout counts in 16ths of a pixel)
    let pdf = render("millimetres", "<style>@page { size: 300pt 150pt; bleed: 3mm }</style>x", &[]);
    let [left, ..] = boxes(&pdf, "BleedBox")[0].unwrap();
    assert!((-8.56..=-8.504).contains(&left), "{left}");
}

#[test]
fn the_marks_are_outside_of_the_bleed() {
    let length = 5.0 * 72.0 / 25.4;
    for (name, css, bleed, offset, lines, circles) in [
        // a page with crop marks has a bleed of 6pt if it does not say another one
        ("crop", "marks: crop", 6.0, 6.0, 8, 0),
        ("both", "marks: cross crop; bleed: 9pt", 9.0, 9.0, 16, 4),
        // the marks do not touch the page without a bleed either
        ("cross_only", "marks: cross", 0.0, 6.0, 8, 4),
    ] {
        let pdf = render(name, &format!("<style>@page {{ size: 300pt 150pt; {css} }}</style>x"), &[]);
        assert_box(&pdf, "TrimBox", 0, PAGE);
        assert_box(&pdf, "BleedBox", 0, around(bleed));
        assert_box(&pdf, "MediaBox", 0, around(offset + length));
        // the page is cut off at the bleed
        let [left, bottom, right, top] = around(bleed);
        let zero = |value: f64| if value == 0.0 { 0.0 } else { value };
        assert!(pdf.contains(&format!("q {} {} {} {} re W n", zero(left), zero(bottom), right - left, top - bottom)), "{css}");
        // the marks are an artifact, in the colour of all inks
        let marks = pdf.split("/Artifact << /Type /Page").nth(1).unwrap().split("EMC").next().unwrap();
        assert!(pdf.contains("/Separation /All /DeviceGray"));
        assert!(marks.contains("CS 1 SCN"), "{marks}");
        assert_eq!((marks.matches(" l ").count(), marks.matches(" c ").count()), (lines, 4 * circles), "{marks}");
        // no point of them is in the bleed
        let tokens: Vec<&str> = marks.split_whitespace().collect();
        for at in (2..tokens.len()).filter(|&at| ["m", "l"].contains(&tokens[at])) {
            let (x, y): (f64, f64) = (tokens[at - 2].parse().unwrap(), tokens[at - 1].parse().unwrap());
            let [left, bottom, right, top] = around(offset - 0.01);
            assert!(x <= left || x >= right || y <= bottom || y >= top, "{css}: a mark at {x} {y}");
        }
    }
}

#[test]
fn the_marks_are_on_every_plate_of_a_cmyk_output() {
    let pdf = render("plates", &format!("{}<style>@page {{ marks: crop }}</style>x", crate::cmyk::PROFILE), &[]);
    assert!(pdf.contains("/Separation /All /DeviceCMYK"));
}

#[test]
fn every_page_has_its_own_bleed_and_marks() {
    let html = "<style>@page { size: 300pt 150pt; bleed: 9pt; marks: crop } @page :first { bleed: 0; marks: none } @page wide { bleed: 12pt }
        .wide { page: wide; break-before: page }</style><p>1<p style='break-before: page'>2<p class=wide>3";
    let pdf = render("pages", html, &[]);
    assert_eq!(boxes(&pdf, "TrimBox").len(), 3);
    assert_box(&pdf, "MediaBox", 0, PAGE);
    assert_eq!(boxes(&pdf, "TrimBox")[0], None);
    assert_box(&pdf, "BleedBox", 1, around(9.0));
    assert_box(&pdf, "BleedBox", 2, around(12.0));
}

#[test]
fn boxes_reach_into_the_bleed_on_every_side() {
    let html = "<style>@page { size: 300pt 150pt; margin: 30pt; bleed: 9pt } body { margin: 0; position: relative; height: 90pt }
        div { position: absolute; background: red; width: 60pt; height: 60pt }</style>
        <div style='left: -39pt; top: -39pt'></div><div style='right: -39pt; bottom: -39pt'></div>";
    let pdf = render("boxes", html, &[]);
    assert_eq!(boxes(&pdf, "TrimBox").len(), 1);
    for rect in ["-9 99 60 60 re", "249 -9 60 60 re"] {
        assert!(pdf.contains(rect), "{rect}");
    }
}

#[test]
fn a_background_image_is_positioned_in_the_page_and_covers_the_bleed() {
    let html = |repeat: &str| format!("<style>@page {{ size: 300pt 150pt; bleed: 9pt; background: linear-gradient(90deg, red, blue) {repeat} }}</style>x");
    // one tile is as large as the page, and the bleed has the ones next to it
    let pdf = render("tiles", &html("repeat"), &[]);
    assert!(pdf.contains("/BBox [ 0 0 300 150 ]") && pdf.contains("-9 -9 318 168 re"), "no tiles");
    let pdf = render("one_tile", &html("no-repeat"), &[]);
    assert!(pdf.contains("/Coords [ 0 75 300 75 ]") && pdf.contains("0 0 300 150 re"));
}

#[test]
fn a_png_and_a_cropped_page_have_no_bleed() {
    let html = "<style>@page { size: 300pt 150pt; bleed: 9pt; marks: crop cross; background: red }</style><p style='width: 60pt'>x</p>";
    let output = run("png", html, &[], "out.png");
    let png = std::fs::read(output.with_file_name("out-1.png")).unwrap();
    let size = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
    assert_eq!((size(16), size(20)), (400, 200));
    let pdf = render("cropped", html, &["--crop"]);
    assert!(!pdf.contains("/Separation") && !pdf.contains("/BleedBox"));
}

#[test]
fn documents_with_marks_conform_to_pdfa() {
    let Some(lib) = crate::conformance::verapdf_lib() else {
        eprintln!("skipped: VERAPDF_LIB is not set (see tools/fetch_verapdf.sh)");
        return;
    };
    let html = "<style>@page { bleed: 3mm; marks: crop cross; background: #eee } h1 { background: red }</style><h1>Title</h1><p>black <a href='#a'>link</a></p><p id=a>x</p>";
    let cmyk = format!("{}{html}", crate::cmyk::PROFILE);
    for (level, name, html) in [("1b", "1b", html), ("3a", "3a", html), ("1b", "1b_cmyk", &cmyk), ("2b", "2b_cmyk", &cmyk), ("3a", "3a_cmyk", &cmyk)] {
        let output = run(name, html, &["--pdfa", level], "out.pdf");
        assert!(crate::conformance::validate(&lib, level, &[output.clone()]).is_empty(), "does not conform to {level}: {}", output.display());
    }
}
