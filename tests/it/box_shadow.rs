//! Outer `box-shadow`: a blurred shadow is a soft mask of samples in the PDF, and the pixels are
//! those of the Gaussian.

use crate::common;
use assert_cmd::prelude::*;

fn run(name: &str, body: &str, options: &[&str]) -> String {
    let dir = common::tmp_dir(module_path!());
    let (input, output) = (dir.join(format!("{name}.html")), dir.join(format!("{name}.pdf")));
    let html = format!(
        "<!doctype html><html lang=en><title>t</title><style>@page{{size:400px 400px;margin:0}}\
         div{{margin:60px;width:200px;height:100px}}</style>{body}"
    );
    std::fs::write(&input, html).unwrap();
    common::umbruch()
        .unwrap()
        .args(["--no-compression", "--no-system-fonts"])
        .args(options)
        .arg(&input)
        .arg(&output)
        .assert()
        .success();
    String::from_utf8_lossy(&common::expand_object_streams(&std::fs::read(output).unwrap())).into_owned()
}

fn images(pdf: &str) -> usize {
    pdf.matches("/Subtype /Image").count()
}

fn masks(pdf: &str) -> usize {
    pdf.matches("/S /Luminosity").count()
}

#[test]
fn a_blurred_shadow_is_a_soft_mask() {
    let pdf = run("blurred", "<div style=\"box-shadow:0 4px 12px #0008\"></div>", &[]);
    assert_eq!(masks(&pdf), 1);
    // the four corners, the four sides and the middle
    assert_eq!(images(&pdf), 9);
    assert!(pdf.contains("/Interpolate true"));
    // the opacity is in the samples
    assert!(!pdf.contains("/ca "), "{pdf}");
}

#[test]
fn a_sharp_shadow_is_a_path() {
    let pdf = run("sharp", "<div style=\"box-shadow:4px 4px 0 2px #0008\"></div>", &[]);
    assert_eq!((masks(&pdf), images(&pdf)), (0, 0));
}

#[test]
fn the_shadow_of_a_box_smaller_than_its_blur_is_one_image() {
    let pdf = run("small", "<div style=\"width:20px;height:20px;box-shadow:0 0 40px #000\"></div>", &[]);
    assert_eq!((masks(&pdf), images(&pdf)), (1, 1));
    // a bar is only cut along its length
    let pdf = run("bar", "<div style=\"height:10px;box-shadow:0 0 20px #000\"></div>", &[]);
    assert_eq!((masks(&pdf), images(&pdf)), (1, 3));
}

#[test]
fn boxes_with_the_same_style_share_the_samples() {
    // a second colour and offset need no mask of their own, a second size only a mask
    let pdf = run(
        "shared",
        "<style>div{margin:20px 60px;height:70px;border-radius:8px}</style>\
         <div style=\"box-shadow:0 2px 10px red\"></div>\
         <div style=\"box-shadow:3px 3px 10px blue\"></div>\
         <div style=\"box-shadow:0 2px 10px red;width:120px\"></div>",
        &[],
    );
    assert_eq!(images(&pdf), 9);
    assert_eq!(pdf.matches("/Type /Group").count().max(pdf.matches("/S /Transparency").count()), 2);
}

#[test]
fn pdfa_has_no_interpolation() {
    let pdf = run("pdfa2", "<div style=\"box-shadow:0 4px 12px #0008\"></div>", &["--pdfa", "2b"]);
    assert_eq!(images(&pdf), 9);
    assert!(!pdf.contains("/Interpolate true"));
}

#[test]
fn pdfa1_does_not_allow_a_blurred_shadow() {
    let dir = common::tmp_dir(module_path!());
    let input = dir.join("pdfa1.html");
    std::fs::write(&input, "<title>t</title><div style=\"height:20px;box-shadow:0 0 9px #000\"></div>").unwrap();
    let output = common::umbruch()
        .unwrap()
        .args(["--no-system-fonts", "--pdfa", "1b"])
        .arg(&input)
        .arg(dir.join("pdfa1.pdf"))
        .assert()
        .failure();
    let message = String::from_utf8_lossy(&output.get_output().stderr).into_owned();
    assert!(message.contains("a blurred `box-shadow`"), "{message}");
}
