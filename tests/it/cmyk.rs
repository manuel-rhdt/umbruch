//! `device-cmyk()` is amounts of ink: they are in the PDF as CSS wrote them. The profile of `@color-profile
//! device-cmyk` is the output intent of the PDF, and with one everything is composited in CMYK.

use crate::common;

use assert_cmd::prelude::*;
use std::path::{Path, PathBuf};
use std::process::Output;

/// A small but complete ICC profile (version 2) of a made-up press: every table has the corners only.
fn press_profile(description: &str) -> Vec<u8> {
    fn lab(c: f64, m: f64, y: f64, k: f64) -> [u8; 3] {
        let light = 100.0 * (1.0 - 0.45 * c) * (1.0 - 0.5 * m) * (1.0 - 0.1 * y) * (1.0 - 0.85 * k);
        let color = 1.0 - 0.9 * k;
        let (a, b) = ((74.0 * m - 37.0 * c) * color, (93.0 * y - 50.0 * c) * color);
        [(light * 2.55).round() as u8, (a + 128.0).round() as u8, (b + 128.0).round() as u8]
    }
    // `mft1`: a table with two points for every channel, between curves that do nothing
    fn table(inputs: usize, outputs: usize, points: Vec<u8>) -> Vec<u8> {
        assert_eq!(points.len(), (1 << inputs) * outputs);
        let mut table = b"mft1\0\0\0\0".to_vec();
        table.extend([inputs as u8, outputs as u8, 2, 0]);
        for entry in 0..9 {
            table.extend(if entry % 4 == 0 { 65536u32 } else { 0 }.to_be_bytes());
        }
        let curves = |count: usize| (0..count).flat_map(|_| 0..=255u8).collect::<Vec<u8>>();
        table.extend(curves(inputs));
        table.extend(points);
        table.extend(curves(outputs));
        table
    }
    let bit = |index: usize, bit: usize| f64::from((index >> bit & 1) as u8);
    let to_lab = (0..16).flat_map(|i| lab(bit(i, 3), bit(i, 2), bit(i, 1), bit(i, 0))).collect();
    // (dark is black, and the hue is made of the inks that are on its side of a* and b*)
    let to_inks = (0..8).flat_map(|i| {
        let (light, red, yellow) = (bit(i, 2), bit(i, 1), bit(i, 0));
        [(1.0 - red) * light, red * light, yellow * light, 1.0 - light].map(|ink| (ink * 255.0) as u8)
    });
    let mut desc = b"desc\0\0\0\0".to_vec();
    desc.extend((description.len() as u32 + 1).to_be_bytes());
    desc.extend(description.as_bytes());
    desc.extend([0; 1 + 8 + 3 + 67]);
    let white = [0xf6d6u32, 0x10000, 0xd32d];
    let mut wtpt = b"XYZ \0\0\0\0".to_vec();
    wtpt.extend(white.iter().flat_map(|value| value.to_be_bytes()));
    let tags = [
        (b"desc", desc),
        (b"cprt", b"text\0\0\0\0Public domain\0".to_vec()),
        (b"wtpt", wtpt),
        (b"A2B0", table(4, 3, to_lab)),
        (b"B2A0", table(3, 4, to_inks.collect())),
    ];
    let mut profile = vec![0; 128];
    profile[8] = 2;
    profile[12..24].copy_from_slice(b"prtrCMYKLab ");
    profile[24..36].copy_from_slice(&[7, 208, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0]);
    profile[36..40].copy_from_slice(b"acsp");
    profile[68..80].copy_from_slice(&white.iter().flat_map(|value| value.to_be_bytes()).collect::<Vec<_>>());
    profile.extend((tags.len() as u32).to_be_bytes());
    let mut offset = profile.len() + 12 * tags.len();
    for (signature, data) in &tags {
        profile.extend(*signature);
        profile.extend((offset as u32).to_be_bytes());
        profile.extend((data.len() as u32).to_be_bytes());
        offset += data.len().next_multiple_of(4);
    }
    for (_, mut data) in tags {
        data.resize(data.len().next_multiple_of(4), 0);
        profile.extend(data);
    }
    let size = profile.len() as u32;
    profile[..4].copy_from_slice(&size.to_be_bytes());
    profile
}

/// `tests/data/cmyk.jpg` with `profile` in it.
fn jpeg_with_profile(profile: &[u8]) -> Vec<u8> {
    let jpeg = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/cmyk.jpg")).unwrap();
    let mut out = jpeg[..2].to_vec();
    out.extend([0xff, 0xe2]);
    out.extend((profile.len() as u16 + 16).to_be_bytes());
    out.extend(b"ICC_PROFILE\0\x01\x01");
    out.extend(profile);
    out.extend(&jpeg[2..]);
    out
}

/// The directory of a test, with the profile `press.icc` and the images `cmyk.jpg` (without a profile),
/// `press.jpg` (with that of the press) and `other.jpg` (with another one).
pub(crate) fn directory(name: &str) -> PathBuf {
    let dir = crate::common::tmp_dir(module_path!()).join(format!("cmyk_{name}"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("press.icc"), press_profile("Test Press")).unwrap();
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/cmyk.jpg"), dir.join("cmyk.jpg")).unwrap();
    std::fs::write(dir.join("press.jpg"), jpeg_with_profile(&press_profile("Test Press"))).unwrap();
    std::fs::write(dir.join("other.jpg"), jpeg_with_profile(&press_profile("Other Press"))).unwrap();
    dir
}

fn run(name: &str, html: &str, args: &[&str]) -> (Output, PathBuf) {
    let dir = directory(name);
    let (input, output) = (dir.join("index.html"), dir.join("out.pdf"));
    let _ = std::fs::remove_file(&output);
    std::fs::write(&input, format!("<!doctype html><html lang=en><title>T</title>{html}")).unwrap();
    let result = common::umbruch().unwrap().args(["--no-compression", "--no-system-fonts"]).args(args).arg(&input).arg(&output).output().unwrap();
    (result, output)
}

fn render_with(name: &str, html: &str, args: &[&str]) -> String {
    let (result, output) = run(name, html, args);
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    String::from_utf8_lossy(&common::expand_object_streams(&std::fs::read(output).unwrap())).into_owned()
}

fn render(name: &str, html: &str) -> String {
    render_with(name, html, &[])
}

pub(crate) const PROFILE: &str = "<style>@color-profile device-cmyk { src: url(press.icc) }</style>";

/// The operands of every `operator` that has `count` of them.
fn operands(pdf: &str, operator: &str, count: usize) -> Vec<Vec<f64>> {
    let tokens: Vec<&str> = pdf.split_whitespace().collect();
    (count..tokens.len())
        .filter(|&at| tokens[at] == operator)
        .filter_map(|at| tokens[at - count..at].iter().map(|token| token.parse().ok()).collect())
        .collect()
}

/// The colour spaces of the transparency groups. (A drawing with a soft mask is a group without one, which is
/// composited in that of the page.)
fn group_spaces(pdf: &str) -> Vec<&str> {
    pdf.split("/S /Transparency")
        .skip(1)
        .filter_map(|rest| rest.split(">>").next().unwrap().split("/CS /").nth(1)?.split_whitespace().next())
        .collect()
}

#[test]
fn inks_are_written_as_they_are() {
    let pdf = render("inks", "<body style='color: device-cmyk(0 0 0 1)'><p style='background: device-cmyk(0, 0.81, 0.81, 0.3)'>x</p>");
    assert_eq!(operands(&pdf, "k", 4), [[0.0, 0.81, 0.81, 0.3], [0.0, 0.0, 0.0, 1.0]]);
    assert_eq!(operands(&pdf, "rg", 3), Vec::<Vec<f64>>::new());
    // without a profile nothing says what the inks are
    assert!(!pdf.contains("/OutputIntents"));
    assert!(!pdf.contains("/Group"));
}

#[test]
fn borders_of_the_black_ink_stay_black_ink() {
    let pdf = render("borders", "<p style='border: 4px outset device-cmyk(0 0 0 0.4)'></p><p style='border: 4px inset device-cmyk(0 0 0 1)'></p>");
    let inks = operands(&pdf, "k", 4);
    assert!(inks.iter().all(|ink| ink[..3] == [0.0, 0.0, 0.0]), "{inks:?}");
    let black = |amount: f64| inks.iter().any(|ink| (ink[3] - amount).abs() < 1e-3);
    // the light one is darkened, 1 - 0.6 * (0.6 - 0.33) / 0.6, and the dark one gets lighter
    assert!(black(0.4) && black(0.73) && black(1.0) && black(0.6), "{inks:?}");
    assert!(operands(&pdf, "rg", 3).is_empty());
}

#[test]
fn a_mix_with_an_ink_is_a_colour() {
    let pdf = render("mix", "<p style='background: color-mix(in srgb, device-cmyk(1 0 0 0), white)'></p>");
    assert_eq!(operands(&pdf, "rg", 3), [[0.501961, 1.0, 1.0]]);
}

#[test]
fn the_profile_is_the_output_intent() {
    let pdf = render("intent", &format!("{PROFILE}<p>x</p>"));
    assert_eq!(pdf.matches("/OutputIntents").count(), 1);
    assert!(pdf.contains("/S /GTS_PDFX"));
    assert!(pdf.contains("/OutputConditionIdentifier (Test Press)"));
    assert!(pdf.contains("/Info (Test Press)"));
    assert_eq!(pdf.matches("/N 4").count(), 1);
    // the file is not one of PDF/X
    assert!(!pdf.contains("GTS_PDFXVersion") && !pdf.contains("pdfxid"));
    // colours that are not inks are sRGB, as in every other document
    assert!(pdf.contains("/DefaultRGB"));
    // PDF/X needs to know where the page is cut
    assert_eq!(pdf.matches("/TrimBox").count(), 1);
}

#[test]
fn neutral_colours_are_the_black_ink_in_a_document_for_a_cmyk_output() {
    let html = "<p>black <span style='color: #808080'>gray</span> <span style='color: #808081'>blueish</span> <span style='color: lab(50 0 0)'>lab</span></p>
        <p style='background: white; border: 3px solid rgb(0 0 0 / 0.5)'></p>
        <svg width=20 height=9><rect width=9 height=9 fill='#808080' stroke=black /></svg>";
    let pdf = render("neutral", &format!("{PROFILE}{html}"));
    // only what is not neutral, and what is not sRGB, keeps its colour
    assert_eq!(operands(&pdf, "rg", 3), [[0.501961, 0.501961, 0.505882]]);
    assert!(operands(&pdf, "RG", 3).is_empty());
    assert!(pdf.contains("/Lab"));
    let mut inks = operands(&pdf, "k", 4);
    inks.extend(operands(&pdf, "K", 4));
    assert!(inks.iter().all(|ink| ink[..3] == [0.0, 0.0, 0.0]), "{inks:?}");
    let count = |black: f64| inks.iter().filter(|ink| (ink[3] - black).abs() < 0.015).count();
    // the black of the press has the lightness 15 and the tints are linear in it: the gray (53.6, or 0.216 of the
    // light) is 0.0191 + 0.9809 * 0.216 of the light of the paper, which is a lightness of 55.2
    assert_eq!((count(0.0), count(0.527)), (1, 2), "{inks:?}");
    assert!(count(1.0) >= 3 && count(0.0) + count(0.527) + count(1.0) == inks.len(), "{inks:?}");

    // without the profile they are what they were
    let plain = render("neutral_rgb", html);
    assert!(operands(&plain, "k", 4).is_empty() && operands(&plain, "K", 4).is_empty());
}

#[test]
fn neutral_gradients_are_the_black_ink_and_images_are_not() {
    let gradient = |css: &str| format!("<div style='height: 20px; background: {css}'></div>");
    let spaces = |name: &str, html: String| -> Vec<String> {
        let pdf = render(name, &format!("{PROFILE}{html}"));
        let mut spaces: Vec<_> =
            pdf.split("/ShadingType").skip(1).map(|rest| rest.split("/ColorSpace /").nth(1).unwrap().split_whitespace().next().unwrap().to_owned()).collect();
        spaces.sort();
        spaces
    };
    for (index, css) in ["linear-gradient(black, white)", "radial-gradient(#222, #ccc)", "conic-gradient(#222, white)", "linear-gradient(in oklab, black, white)"].iter().enumerate() {
        assert_eq!(spaces(&format!("neutral_gradient_{index}"), gradient(css)), ["DeviceCMYK"], "{css}");
    }
    assert_eq!(spaces("neutral_gradient_faded", gradient("linear-gradient(black, transparent)")), ["DeviceCMYK", "DeviceGray"]);
    assert_eq!(spaces("neutral_gradient_red", gradient("linear-gradient(black, red)")), ["DeviceRGB"]);
    let svg = "<svg width=9 height=9><linearGradient id=g><stop stop-color=black /><stop offset=1 stop-color=white /></linearGradient><rect width=9 height=9 fill='url(#g)'/></svg>";
    assert_eq!(spaces("neutral_gradient_svg", svg.into()), ["DeviceCMYK"]);
    let pixel = "<img src='data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNoaGgAAAMEAYFL09IQAAAAAElFTkSuQmCC'>";
    assert!(render("neutral_image", &format!("{PROFILE}{pixel}")).contains("/ColorSpace /DeviceRGB"));
}

#[test]
fn a_luminance_mask_is_not_made_of_inks() {
    // full black ink is not without light, so it would not hide everything
    let html = "<svg width=40 height=20><defs><linearGradient id=g><stop stop-color=black /><stop offset=1 stop-color=white /></linearGradient>
        <pattern id=p width=5 height=5 patternUnits=userSpaceOnUse><rect width=5 height=5 fill=black /></pattern>
        <mask id=m><rect width=20 height=20 fill=black /><rect width=9 height=9 fill='device-cmyk(0 0 0 1)'/><rect x=20 width=9 height=9 fill='url(#g)'/><rect width=5 height=5 fill='url(#p)'/></mask></defs>
        <rect width=40 height=20 fill=red mask='url(#m)'/><rect width=5 height=5 fill='url(#p)'/></svg>";
    let pdf = render("mask", &format!("{PROFILE}{html}"));
    // (the pattern is painted in the mask and outside of it, where it is black ink)
    assert_eq!(operands(&pdf, "k", 4), [[0.0, 0.0, 0.0, 1.0]]);
    assert!(pdf.contains("0 g ") && pdf.contains("/ColorSpace /DeviceGray"));
    assert!(!pdf.contains("/ColorSpace /DeviceCMYK") && !pdf.contains("/ColorSpace /DeviceRGB"));
    // without a profile the mask is sRGB
    let plain = render("mask_rgb", html);
    assert!(operands(&plain, "k", 4).is_empty() && !plain.contains("0 g "));
}

#[test]
fn a_file_that_is_not_the_profile_of_a_cmyk_output_is_ignored() {
    let dir = directory("bad_profiles");
    let mut scanner = press_profile("Scanner");
    scanner[12..16].copy_from_slice(b"scnr");
    std::fs::write(dir.join("scanner.icc"), scanner).unwrap();
    let mut rgb = press_profile("RGB");
    rgb[16..20].copy_from_slice(b"RGB ");
    std::fs::write(dir.join("rgb.icc"), rgb).unwrap();
    for (file, message) in [
        ("missing.icc", "cannot read the profile"),
        ("cmyk.jpg", "not a usable ICC profile"),
        ("scanner.icc", "not the profile of a CMYK output"),
        ("rgb.icc", "not the profile of a CMYK output"),
    ] {
        let (result, output) = run("bad_profiles", &format!("<style>@color-profile device-cmyk {{ src: url({file}) }}</style><p>x</p>"), &[]);
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(result.status.success() && stderr.contains(message), "{file}: {stderr}");
        assert_eq!(stderr.matches("@color-profile").count(), 1, "{stderr}");
        assert!(!String::from_utf8_lossy(&common::expand_object_streams(&std::fs::read(output).unwrap())).contains("/OutputIntents"), "{file}");
    }
}

const TRANSPARENT: &str = "<style>
    .blend { background: linear-gradient(red, blue), device-cmyk(1 0 0 0); background-blend-mode: multiply; height: 9px }
    </style>
    <p style='opacity: 0.5'>a <b style='background: red'>b</b></p><div class=blend></div>
    <svg width=20 height=20><mask id=m mask-type=alpha><rect width=9 height=9 opacity=0.5 /></mask><mask id=l><rect width=9 height=9 fill=white /></mask>
    <g mask='url(#m)'><rect width=9 height=9 /><rect width=5 height=5 fill=red /></g><g mask='url(#l)'><rect width=9 height=9 /><rect width=5 height=5 fill=red /></g></svg>";

#[test]
fn transparency_is_composited_in_the_inks_of_the_output() {
    let pdf = render("groups", &format!("{PROFILE}{TRANSPARENT}"));
    let spaces = group_spaces(&pdf);
    assert!(spaces.len() >= 5, "{spaces:?}");
    // (the masks of brightness are gray)
    assert!(spaces.iter().all(|space| ["DeviceCMYK", "DeviceGray"].contains(space)), "{spaces:?}");
    // the page is a group too
    let page = pdf.split("/Type /Page\n").nth(1).unwrap().split("endobj").next().unwrap();
    assert!(page.contains("/Group") && page.contains("/CS /DeviceCMYK"), "{page}");

    // without the profile it is RGB, and the page is no group
    let plain = render("groups_rgb", TRANSPARENT);
    let plain_spaces = group_spaces(&plain);
    assert_eq!(plain_spaces.len(), spaces.len() - 1);
    assert!(plain_spaces.iter().all(|space| ["DeviceRGB", "DeviceGray"].contains(space)), "{plain_spaces:?}");
}

#[cfg(feature = "embedded-fonts")]
#[test]
fn colour_glyphs_are_composited_in_the_inks_of_the_output() {
    let pdf = render("emoji", &format!("{PROFILE}<p>😀 👍🏽</p>"));
    let spaces = group_spaces(&pdf);
    assert!(spaces.len() >= 3 && !spaces.contains(&"DeviceRGB"), "{spaces:?}");
}

#[test]
fn gradients_between_inks_are_shadings_of_inks() {
    let spaces = |name: &str, gradient: &str| -> Vec<String> {
        let pdf = render(name, &format!("<div style='height: 20px; background: {gradient}'></div>"));
        pdf.split("/ShadingType").skip(1).map(|rest| rest.split("/ColorSpace /").nth(1).unwrap().split_whitespace().next().unwrap().to_owned()).collect()
    };
    for (index, gradient) in [
        "linear-gradient(device-cmyk(0 0 0 1), device-cmyk(0 0 0 0))",
        "radial-gradient(device-cmyk(0 1 0 0), device-cmyk(0 0 1 0))",
        "conic-gradient(device-cmyk(0 1 0 0), device-cmyk(0 0 1 0))",
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(spaces(&format!("gradient_{index}"), gradient), ["DeviceCMYK"], "{gradient}");
    }
    let mut faded = spaces("gradient_faded", "linear-gradient(device-cmyk(0 1 0 0), transparent)");
    faded.sort();
    assert_eq!(faded, ["DeviceCMYK", "DeviceGray"]);
    // white is no ink
    assert_eq!(spaces("gradient_white", "linear-gradient(device-cmyk(0 0 0 1), white)"), ["DeviceCMYK"]);
    assert_eq!(spaces("gradient_mixed", "linear-gradient(device-cmyk(0 0 0 1), red)"), ["DeviceRGB"]);
    assert_eq!(spaces("gradient_space", "linear-gradient(in srgb, device-cmyk(0 0 0 1), device-cmyk(0 0 0 0))"), ["DeviceRGB"]);
}

#[test]
fn svg_images_have_inks() {
    let pdf = render(
        "svg",
        "<body style='color: device-cmyk(0 0 0 0.9)'><svg width=60 height=20>
         <linearGradient id=g><stop stop-color='device-cmyk(1 0 0 0)'/><stop offset=1 stop-color=black stop-opacity=0 /></linearGradient>
         <rect width=9 height=9 fill='device-cmyk(0 1 0 0)' stroke='device-cmyk(0, 0, 1, 0)'/>
         <rect x=20 width=9 height=9 fill=currentColor /><rect x=40 width=9 height=9 fill='url(#g)'/></svg>",
    );
    assert_eq!(operands(&pdf, "k", 4), [[0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 0.0, 0.9]]);
    assert_eq!(operands(&pdf, "K", 4), [[0.0, 0.0, 1.0, 0.0]]);
    assert!(pdf.contains("/ColorSpace /DeviceCMYK"));
    assert!(!pdf.contains("/ColorSpace /DeviceRGB"));
}

#[test]
fn an_image_with_the_profile_of_the_output_has_its_inks() {
    let images = "<img src=cmyk.jpg><img src=press.jpg><img src=other.jpg>";
    let count = |pdf: &str| (pdf.matches("/ColorSpace /DeviceCMYK").count(), pdf.matches("/ColorSpace [ /ICCBased").count());
    assert_eq!(count(&render("images", &format!("{PROFILE}{images}"))), (2, 1));
    // for a document without an output both profiles say something
    assert_eq!(count(&render("images_plain", images)), (1, 2));
}

#[test]
fn inks_need_the_profile_in_pdfa() {
    for (level, name) in [("2b", "PDF/A"), ("1b", "PDF/A-1")] {
        for (index, html) in [
            "<p style='color: device-cmyk(0 0 0 1)'>x</p>",
            "<div style='height: 9px; background: linear-gradient(device-cmyk(0 0 0 1), device-cmyk(0 0 0 0))'></div>",
            "<svg width=9 height=9><rect width=9 height=9 fill='device-cmyk(0 0 0 1)'/></svg>",
        ]
        .iter()
        .enumerate()
        {
            let (result, output) = run(&format!("pdfa_{level}_{index}"), html, &["--pdfa", level]);
            let stderr = String::from_utf8_lossy(&result.stderr);
            assert!(!result.status.success(), "{level}: {html}");
            assert!(stderr.contains(name) && stderr.contains("@color-profile device-cmyk"), "{stderr}");
            assert!(!output.exists(), "the file is kept");
        }
    }
    let pdf = render_with("pdfa_profile", &format!("{PROFILE}<p style='color: device-cmyk(0 0 0 1)'>x</p><img alt=x src=cmyk.jpg>"), &["--pdfa", "2b"]);
    assert_eq!(pdf.matches("/OutputIntents").count(), 1);
    assert!(pdf.contains("/S /GTS_PDFA1") && pdf.contains("/OutputConditionIdentifier (Test Press)"));
}

#[test]
fn a_profile_of_version_4_is_not_for_pdfa1() {
    let dir = directory("version4");
    let mut profile = press_profile("Test Press");
    profile[8] = 4;
    std::fs::write(dir.join("press4.icc"), profile).unwrap();
    let html = "<style>@color-profile device-cmyk { src: url(press4.icc) }</style><p>x</p>";
    let (result, _) = run("version4", html, &["--pdfa", "1b"]);
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success() && stderr.contains("PDF/A-1") && stderr.contains("version 4"), "{stderr}");
    assert!(run("version4", html, &["--pdfa", "2b"]).0.status.success());
}

#[test]
fn documents_with_a_cmyk_output_conform_to_pdfa() {
    let Some(lib) = crate::conformance::verapdf_lib() else {
        eprintln!("skipped: VERAPDF_LIB is not set (see tools/fetch_verapdf.sh)");
        return;
    };
    // (veraPDF has no profile for PDF/X. PDF/A has the same rules for device colours and output intents.)
    let inks = "<style>body { color: device-cmyk(0 0 0 1) } div { height: 9px; background: linear-gradient(device-cmyk(0 0 0 1), device-cmyk(0 0 0 0)) }</style>
        <p>x <b style='color: red'>red</b></p><div></div><img alt=a src=cmyk.jpg><img alt=b src=press.jpg><img alt=c src=other.jpg>";
    for (level, html) in [("1b", format!("{PROFILE}{inks}")), ("2b", format!("{PROFILE}{inks}{TRANSPARENT}")), ("3a", format!("{PROFILE}{inks}{TRANSPARENT}"))] {
        let (result, output) = run(&format!("conformance_{level}"), &html, &["--pdfa", level]);
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        assert!(crate::conformance::validate(&lib, level, &[output.clone()]).is_empty(), "does not conform to {level}: {}", output.display());
    }
}

/// Whether fills overprint at every `operator` of the content of the first page.
fn fills_overprint(pdf: &str, operator: &str) -> Vec<bool> {
    let page = pdf.split("/Type /Page\n").nth(1).unwrap().split("endobj").next().unwrap();
    let content = pdf.split("stream\n").find(|stream| stream.contains(" TJ")).expect("a stream with text");
    let (mut overprint, mut saved, mut previous, mut found) = (false, vec![], "", vec![]);
    for token in content.split_whitespace() {
        match token {
            "q" => saved.push(overprint),
            "Q" => overprint = saved.pop().unwrap(),
            "gs" => {
                let state = page.split(&format!("{previous} <<")).nth(1).unwrap().split(">>").next().unwrap();
                overprint = if state.contains("/op ") { state.contains("/op true") } else { overprint };
            }
            _ if token == operator => found.push(overprint),
            _ => {}
        }
        previous = token;
    }
    found
}

#[test]
fn black_text_and_lines_overprint() {
    let cyan = "background: device-cmyk(1 0 0 0)";
    // `op` is for fills (and text) and `OP` for strokes
    for (name, state, html) in [
        ("text", "/op true", format!("<p style='{cyan}'>x")),
        ("ink", "/op true", format!("<p style='{cyan}; color: device-cmyk(0 0 0 1)'>x")),
        ("solid", "/OP true", format!("<div style='{cyan}; height: 9px; border: 3px solid black'></div>")),
        ("dashed", "/op true", format!("<div style='{cyan}; height: 9px; border: 3px dashed black'></div>")),
        ("rounded", "/op true", format!("<div style='{cyan}; height: 9px; border: 3px solid black; border-radius: 5px'></div>")),
        ("underline", "/OP true", format!("<p style='{cyan}; color: white; text-decoration: underline; text-decoration-color: black'>x")),
        ("svg_line", "/OP true", "<svg width=9 height=9><path d='M0 0h9' stroke=black /></svg>".to_owned()),
        ("svg_text", "/op true", "<svg width=9 height=9><text y=9>x</text></svg>".to_owned()),
    ] {
        let pdf = render(&format!("overprint_{name}"), &format!("{PROFILE}{html}"));
        assert!(pdf.contains(state) && pdf.contains("/OPM 1"), "{name}");
    }
    // what is no line, is transparent, or has another ink knocks out
    for (name, html) in [
        ("background", "<div style='height: 9px; background: black'></div>"),
        ("svg_shape", "<svg width=9 height=9><rect width=9 height=9 /></svg>"),
        ("gray", "<p style='color: #888'>x"),
        ("white", "<p style='color: white'>x"),
        ("transparent", "<p style='color: rgb(0 0 0 / 99%)'>x"),
        ("svg_transparent", "<svg width=9 height=9><path d='M0 0h9' stroke=black stroke-opacity=.5 /></svg>"),
        ("own_black", "<p style='color: device-cmyk(.01 0 0 1)'>x"),
        ("own_gray", "<p style='color: device-cmyk(0 0 0 .99)'>x"),
        ("shadow", "<div style='height: 9px; box-shadow: 0 0 9px black'></div>"),
        ("mask", "<svg width=9 height=9><mask id=m><path d='M0 0h9' stroke=black /></mask><rect width=9 height=9 fill=red mask='url(#m)' /></svg>"),
    ] {
        assert!(!render(&format!("knock_out_{name}"), &format!("{PROFILE}{html}")).contains("/OPM"), "{name}");
    }
    // the file has to be for a press
    assert!(!render("overprint_no_press", "<p style='color: device-cmyk(0 0 0 1)'>x").contains("/OPM"));
}

#[test]
fn a_drawing_with_a_soft_mask_has_inks() {
    let html = "<svg width=40 height=20><mask id=m><circle cx=9 cy=9 r=9 fill=white /></mask>\
                <g mask='url(#m)'><rect width=40 height=20 fill=black /><text y=9>x</text></g></svg>";
    let pdf = render("masked_drawing", &format!("{PROFILE}<body style='background: device-cmyk(1 0 0 0)'>{html}"));
    // the drawing, the mask, and what it is for, which is composited in the inks as the page is
    assert_eq!(pdf.matches("/Subtype /Form").count(), 3, "{pdf}");
    assert_eq!(group_spaces(&pdf), ["DeviceGray", "DeviceCMYK", "DeviceCMYK"]);
    let inks = operands(&pdf, "k", 4);
    assert!(inks.contains(&vec![0.0, 0.0, 0.0, 1.0]) && operands(&pdf, "rg", 3).is_empty(), "{inks:?}");
    // the area knocks out, the text after it overprints
    assert!(pdf.contains("h f q /GS0 gs BT") && pdf.contains("/op true") && !pdf.contains("/OP true"), "{pdf}");
}

#[test]
fn what_follows_black_text_knocks_out() {
    let pdf = render(
        "overprint_ends",
        &format!("{PROFILE}<p>a<b style='color: red'>b</b>c</p><img alt=a src=cmyk.jpg><p style='background: black; color: white'>d</p>"),
    );
    let text = fills_overprint(&pdf, "TJ");
    assert_eq!((text.first(), text.iter().filter(|&&overprint| overprint).count()), (Some(&true), 2), "{text:?}");
    assert_eq!(fills_overprint(&pdf, "Do"), [false]);
    assert_eq!(fills_overprint(&pdf, "f"), [false]);
}

#[test]
fn colour_glyphs_of_a_drawing_knock_out() {
    let pdf = render("overprint_emoji", &format!("{PROFILE}<svg width=99 height=20><text y=15>a\u{1f600}</text></svg>"));
    // (the letter overprints, and the glyph with its own colours is painted after that is switched off)
    let states: Vec<&str> = pdf.lines().filter(|line| line.starts_with("/op ")).collect();
    assert_eq!(states, ["/op true", "/op false"]);
}
