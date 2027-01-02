//! `@font-face` with fonts from files next to the document, `data:` URIs and installed fonts:
//! which fonts end up embedded.

use crate::common;

use std::path::{Path, PathBuf};

pub(crate) fn work_dir(name: &str) -> PathBuf {
    let dir = crate::common::tmp_dir(module_path!()).join(format!("font_face__{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(common::wpt_fonts().join("Ahem.ttf"), dir.join("Ahem.ttf")).unwrap();
    dir
}

/// The names of the fonts that the PDF of `html` embeds, in the directory `dir`.
pub(crate) fn embedded(dir: &Path, html: &str) -> Vec<String> {
    let (fonts, _) = render(dir, html);
    fonts
}

fn render(dir: &Path, html: &str) -> (Vec<String>, String) {
    let input = dir.join("index.html");
    let output = dir.join("index.pdf");
    std::fs::write(&input, html).unwrap();
    let out = common::umbruch()
        .unwrap()
        .args(["--no-compression", "--no-system-fonts"])
        .arg(&input)
        .arg(&output)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let pdf = String::from_utf8_lossy(&common::expand_object_streams(&std::fs::read(output).unwrap())).into_owned();
    let mut fonts: Vec<String> = pdf
        .split("/BaseFont /")
        .skip(1)
        .map(|rest| rest.split(|c: char| c.is_whitespace() || c == '/').next().unwrap().to_owned())
        .map(|name| name.split('+').last().unwrap().trim_end_matches("-Identity-H").to_owned())
        .collect();
    fonts.sort();
    fonts.dedup();
    (fonts, String::from_utf8_lossy(&out.stderr).into_owned())
}

fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | (*b as u32) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[test]
fn a_font_file_next_to_the_document() {
    let dir = work_dir("file");
    let html = r#"<style>@font-face { font-family: "My Ahem"; src: url(Ahem.ttf) format("truetype"); }</style>
        <p style="font-family: 'My Ahem'">Hello</p>"#;
    assert_eq!(embedded(&dir, html), ["Ahem"]);
    // family names are not case-sensitive
    let html = html.replace("'My Ahem'", "'MY ahem'");
    assert_eq!(embedded(&dir, &html), ["Ahem"]);
}

#[test]
fn a_data_uri() {
    let dir = work_dir("data");
    let data = std::fs::read(dir.join("Ahem.ttf")).unwrap();
    let html = format!(
        r#"<style>@font-face {{ font-family: Inline; src: url("data:font/ttf;base64,{}"); }}</style>
        <p style="font-family: Inline">Hello</p>"#,
        base64(&data)
    );
    assert_eq!(embedded(&dir, &html), ["Ahem"]);
}

#[test]
fn the_face_hides_installed_fonts_of_its_name() {
    let dir = work_dir("shadow");
    let plain = r#"<p style="font-family: Helvetica">Hello</p>"#;
    assert_eq!(embedded(&dir, plain), ["TeXGyreHeros-Regular"]);
    let html = format!("<style>@font-face {{ font-family: Helvetica; src: url(Ahem.ttf); }}</style>{plain}");
    assert_eq!(embedded(&dir, &html), ["Ahem"]);
}

#[test]
fn a_source_that_fails_falls_through_to_the_next() {
    let dir = work_dir("sources");
    let html = r#"<style>@font-face { font-family: X;
            src: url(missing.ttf), url(../../etc/passwd), url(https://example.com/a.ttf), local("No Such Font"), url(Ahem.ttf); }</style>
        <p style="font-family: X">Hello</p>"#;
    assert_eq!(embedded(&dir, html), ["Ahem"]);
}

#[test]
fn a_family_without_a_usable_source_is_skipped_in_the_font_family_list() {
    let dir = work_dir("failed");
    // not the installed font of that name either
    let html = r#"<style>@font-face { font-family: Helvetica; src: url(missing.ttf); }</style>
        <p style="font-family: Helvetica, Courier">Hello</p>"#;
    assert_eq!(embedded(&dir, html), ["TeXGyreCursor-Regular"]);
    // a woff file that is not one: the rule is skipped, not the document
    std::fs::write(dir.join("font.woff"), b"wOFF....").unwrap();
    let html = r#"<style>@font-face { font-family: W; src: url(font.woff) format("woff"), url(font.woff); }</style>
        <p style="font-family: W, Courier">Hello</p>"#;
    assert_eq!(embedded(&dir, html), ["TeXGyreCursor-Regular"]);
}

#[test]
fn local_fonts_by_their_postscript_name() {
    let dir = work_dir("local");
    let html = r#"<style>@font-face { font-family: Alias; src: local("TeXGyreTermes-Bold"); }</style>
        <p style="font-family: Alias">Hello</p>"#;
    assert_eq!(embedded(&dir, html), ["TeXGyreTermes-Bold"]);
}

#[test]
fn faces_are_chosen_by_weight_and_style() {
    let dir = work_dir("weights");
    let faces = r#"<style>
        @font-face { font-family: Duo; src: url(Ahem.ttf); }
        @font-face { font-family: Duo; font-weight: bold; src: local("TeXGyreHeros-Bold"); }
        @font-face { font-family: Duo; font-style: italic; src: local("TeXGyreCursor-Italic"); }
        </style>"#;
    let page = |style: &str| format!("{faces}<p style=\"font-family: Duo; {style}\">Hello</p>");
    assert_eq!(embedded(&dir, &page("")), ["Ahem"]);
    assert_eq!(embedded(&dir, &page("font-weight: bold")), ["TeXGyreHeros-Bold"]);
    assert_eq!(embedded(&dir, &page("font-weight: 600")), ["TeXGyreHeros-Bold"]);
    assert_eq!(embedded(&dir, &page("font-weight: 300")), ["Ahem"]);
    assert_eq!(embedded(&dir, &page("font-style: italic")), ["TeXGyreCursor-Italic"]);
    // no bold italic face: the style is more important than the weight
    assert_eq!(embedded(&dir, &page("font-style: italic; font-weight: bold")), ["TeXGyreCursor-Italic"]);
}

#[test]
fn a_weight_range_matches_all_of_its_weights() {
    let dir = work_dir("range");
    let html = |weight: u32| {
        format!(
            r#"<style>@font-face {{ font-family: R; font-weight: 200 800; src: url(Ahem.ttf); }}</style>
            <p style="font-family: R; font-weight: {weight}">Hello</p>"#
        )
    };
    for weight in [200, 400, 700, 800, 900, 100] {
        assert_eq!(embedded(&dir, &html(weight)), ["Ahem"], "{weight}");
    }
}

#[test]
fn the_later_of_two_equal_faces_wins() {
    let dir = work_dir("later");
    let html = r#"<style>
        @font-face { font-family: Twice; src: local("TeXGyreHeros-Regular"); }
        @font-face { font-family: Twice; src: url(Ahem.ttf); }
        </style><p style="font-family: Twice">Hello</p>"#;
    assert_eq!(embedded(&dir, html), ["Ahem"]);
}

#[test]
fn media_blocks_and_invalid_rules() {
    let dir = work_dir("media");
    let html = |media: &str| {
        format!(
            r#"<style>@media {media} {{ @font-face {{ font-family: M; src: url(Ahem.ttf); }} }}
            @font-face {{ font-family: Broken }}
            @font-face {{ src: url(Ahem.ttf) }}</style>
            <p style="font-family: M, Courier">Hello</p>"#
        )
    };
    assert_eq!(embedded(&dir, &html("print")), ["Ahem"]);
    assert_eq!(embedded(&dir, &html("screen")), ["TeXGyreCursor-Regular"]);
}

#[test]
fn urls_are_relative_to_the_style_sheet() {
    let dir = work_dir("linked");
    std::fs::create_dir_all(dir.join("css")).unwrap();
    std::fs::copy(dir.join("Ahem.ttf"), dir.join("css/Sheet.ttf")).unwrap();
    std::fs::write(
        dir.join("css/style.css"),
        "@font-face { font-family: Linked; src: url(Sheet.ttf); }",
    )
    .unwrap();
    let html = r#"<link rel="stylesheet" href="css/style.css">
        <p style="font-family: Linked">Hello</p>"#;
    assert_eq!(embedded(&dir, html), ["Ahem"]);
}

#[test]
fn different_fonts_with_the_same_name_are_both_embedded() {
    let dir = work_dir("same_name");
    let mut data = std::fs::read(dir.join("Ahem.ttf")).unwrap();
    // the last byte belongs to the data of a table that is not read
    *data.last_mut().unwrap() ^= 0xFF;
    std::fs::write(dir.join("Ahem2.ttf"), &data).unwrap();
    let html = r#"<style>
        @font-face { font-family: One; src: url(Ahem.ttf); }
        @font-face { font-family: Two; src: url(Ahem2.ttf); }
        @font-face { font-family: Three; src: url(Ahem.ttf); }
        </style>
        <p style="font-family: One">a</p><p style="font-family: Two">b</p><p style="font-family: Three">c</p>"#;
    let fonts = embedded(&dir, html);
    // (the same file twice is one font)
    assert_eq!(fonts.len(), 2, "{fonts:?}");
    assert!(fonts.iter().all(|name| name.starts_with("Ahem")), "{fonts:?}");
}

#[test]
fn the_text_of_inline_svg_uses_the_faces_too() {
    let dir = work_dir("svg");
    let html = r#"<style>@font-face { font-family: Vector; src: url(Ahem.ttf); }</style>
        <svg width="200" height="50"><text x="5" y="30" font-family="Vector" font-size="20">Hello</text></svg>"#;
    assert_eq!(embedded(&dir, html), ["Ahem"]);
}

#[test]
fn the_text_of_img_svg_uses_the_faces_too() {
    let dir = work_dir("img_svg");
    std::fs::write(
        dir.join("t.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="50"><text x="5" y="30" font-family="Vector" font-size="20">Hello</text></svg>"#,
    )
    .unwrap();
    let html = r#"<style>@font-face { font-family: Vector; src: url(Ahem.ttf); }</style><img src="t.svg">"#;
    assert_eq!(embedded(&dir, html), ["Ahem"]);
}

#[test]
fn the_characters_of_a_face_without_glyphs_use_fallback_fonts() {
    let dir = work_dir("fallback");
    // Ahem has no Greek letters, but has glyphs for the Latin ones
    let html = r#"<style>@font-face { font-family: F; src: url(Ahem.ttf); }</style>
        <p style="font-family: F">abc α</p>"#;
    let fonts = embedded(&dir, html);
    assert!(fonts.contains(&"Ahem".to_owned()) && fonts.len() > 1, "{fonts:?}");
}

fn web_font(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/fonts").join(name)).unwrap()
}

#[test]
fn woff_and_woff2_fonts_are_used() {
    let dir = work_dir("woff");
    for name in ["Ahem.woff", "Ahem.woff2"] {
        std::fs::write(dir.join(name), web_font(name)).unwrap();
    }
    // the only source of the family: if it could not be read, the text would be set in Courier
    for (url, format) in [("Ahem.woff", "woff"), ("Ahem.woff2", "woff2")] {
        let html = format!(
            r#"<style>@font-face {{ font-family: W; src: url({url}) format("{format}"); }}</style>
            <p style="font-family: W, Courier">Hello</p>"#
        );
        assert_eq!(embedded(&dir, &html), ["Ahem"], "{url}");
    }
}

#[test]
fn woff2_font_from_a_data_uri_and_the_formats_of_a_source_list() {
    let dir = work_dir("woff_data");
    let uri = format!("data:font/woff2;base64,{}", base64(&web_font("Ahem.woff2")));
    let html = format!(
        r#"<style>@font-face {{ font-family: D; src: url("{uri}") format("woff2"), url(missing.ttf); }}</style>
        <p style="font-family: D, Courier">Hello</p>"#
    );
    assert_eq!(embedded(&dir, &html), ["Ahem"]);
}

/// A directory with a variable font: `wght` from 100 to 900, `wdth` from 75 to 125 and `opsz` from
/// 8 to 144, whose default instance is `RobotoExtremo-Regular` (400, 100 and 12). It has the
/// letters e, t and x.
fn variable_font_dir(name: &str) -> PathBuf {
    let dir = work_dir(name);
    let font = common::wpt_fonts().join("../css/css-fonts/support/fonts/RobotoExtremo-VF.subset.ttf");
    std::fs::copy(font, dir.join("Variable.ttf")).unwrap();
    dir
}

#[test]
fn the_font_properties_choose_the_instance_of_a_variable_font() {
    let dir = variable_font_dir("variable");
    let instance = |descriptors: &str, style: &str| {
        let html = format!(
            r#"<style>@font-face {{ font-family: V; src: url(Variable.ttf); {descriptors} }}</style>
            <p style="font-family: V; font-optical-sizing: none; {style}">text</p>"#
        );
        embedded(&dir, &html).join(" ")
    };
    assert_eq!(instance("", ""), "RobotoExtremo-Regular");
    assert_eq!(instance("", "font-weight: bold"), "RobotoExtremo_700wght");
    assert_eq!(instance("", "font-weight: 350.5"), "RobotoExtremo_350.5wght");
    assert_eq!(instance("", "font-stretch: semi-expanded"), "RobotoExtremo_112.5wdth");
    assert_eq!(instance("", "font-width: 80%"), "RobotoExtremo_80wdth");
    assert_eq!(instance("", "font: condensed 700 12px V"), "RobotoExtremo_700wght_75wdth");
    // the values are limited to those of the font
    assert_eq!(instance("", "font-weight: 1000; font-stretch: 50%"), "RobotoExtremo_900wght_75wdth");
    // and before that to those of the descriptors
    let ranges = "font-weight: 300 600; font-stretch: normal";
    assert_eq!(instance(ranges, "font-weight: 900; font-stretch: 125%"), "RobotoExtremo_600wght");
    assert_eq!(instance(ranges, "font-weight: 100"), "RobotoExtremo_300wght");
    // the settings of the axes override that, those of the property the ones of the descriptor
    let settings = "font-weight: 400; font-variation-settings: 'wght' 200, 'wdth' 90";
    assert_eq!(instance(settings, "font-weight: 700"), "RobotoExtremo_200wght_90wdth");
    assert_eq!(instance(settings, "font-variation-settings: 'wdth' 110"), "RobotoExtremo_200wght_110wdth");
    // the `font` shorthand resets them
    assert_eq!(instance("", "font-variation-settings: 'wght' 200; font-stretch: 80%; font: 12px V"), "RobotoExtremo-Regular");
    // a font without the axes is what it is
    let html = r#"<style>@font-face { font-family: S; src: url(Ahem.ttf); font-variation-settings: "wght" 700; }</style>
        <p style="font-family: S; font-weight: 900; font-variation-settings: 'wdth' 50">text</p>"#;
    assert_eq!(embedded(&dir, html), ["Ahem"]);
}

#[test]
fn the_optical_size_follows_the_font_size() {
    let dir = variable_font_dir("optical_size");
    let html = |style: &str| {
        format!(
            r#"<style>@font-face {{ font-family: V; src: url(Variable.ttf); }}
            p {{ font-family: V; {style} }}</style>
            <p style="font-size: 12px">text</p><p style="font-size: 24px">text</p><p style="font-size: 200px">text</p>"#
        )
    };
    assert_eq!(embedded(&dir, &html("")), ["RobotoExtremo-Regular", "RobotoExtremo_144opsz", "RobotoExtremo_24opsz"]);
    assert_eq!(embedded(&dir, &html("font-optical-sizing: none")), ["RobotoExtremo-Regular"]);
    assert_eq!(embedded(&dir, &html("font-variation-settings: 'opsz' 30")), ["RobotoExtremo_30opsz"]);
}

#[test]
fn a_variable_font_is_a_fallback_font_in_the_instance_of_the_text() {
    let dir = variable_font_dir("variable_fallback");
    // Termes has all of the letters, the variable font only some: the rest is set in the next font
    let html = r#"<style>@font-face { font-family: V; src: url(Variable.ttf); font-weight: 1 1000; }</style>
        <p style="font-family: V, 'TeX Gyre Termes'; font-weight: 700; font-optical-sizing: none">text and more</p>"#;
    assert_eq!(embedded(&dir, html), ["RobotoExtremo_700wght", "TeXGyreTermes-Bold"]);
    // Ahem has no ellipsis, and what comes next is asked for the weight as well
    let html = r#"<style>
        @font-face { font-family: V; src: url(Variable.ttf); }
        @font-face { font-family: Latin; src: url(Halt.ttf); }</style>
        <p style="font-family: Latin, V; font-weight: 250; font-optical-sizing: none">（x）</p>"#;
    std::fs::write(dir.join("Halt.ttf"), web_font("HaltTest.ttf")).unwrap();
    let fonts = embedded(&dir, html);
    assert!(fonts.contains(&"RobotoExtremo_250wght".to_owned()), "{fonts:?}");
}

/// A font that is installed has no descriptors, and takes what the properties ask for.
#[test]
fn installed_variable_fonts_have_instances_too() {
    let dir = variable_font_dir("variable_installed");
    let fonts = dir.join("fonts");
    std::fs::create_dir_all(&fonts).unwrap();
    std::fs::rename(dir.join("Variable.ttf"), fonts.join("Variable.ttf")).unwrap();
    std::fs::write(
        dir.join("index.html"),
        r#"<p style="font: 650 12px RobotoExtremo">ext</p><p style="font: 650 24px RobotoExtremo">ext</p>"#,
    )
    .unwrap();
    let out = common::umbruch()
        .unwrap()
        .args(["--no-compression", "--no-system-fonts", "--font-dir"])
        .arg(&fonts)
        .args([dir.join("index.html"), dir.join("index.pdf")])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let pdf = common::expand_object_streams(&std::fs::read(dir.join("index.pdf")).unwrap());
    let pdf = String::from_utf8_lossy(&pdf);
    for name in ["+RobotoExtremo_650wght", "+RobotoExtremo_650wght_24opsz"] {
        assert!(pdf.contains(name), "{name}");
    }
}

/// `usvg` draws the outlines of the font file: the text of an SVG image is set in the default
/// instance, and not in a font that its outlines are not from.
#[test]
fn the_text_of_svg_uses_the_default_instance() {
    let dir = variable_font_dir("variable_svg");
    let html = r#"<style>@font-face { font-family: V; src: url(Variable.ttf); }</style>
        <svg width="200" height="50"><text x="5" y="30" font-family="V" font-weight="700" font-size="20">text</text></svg>"#;
    assert_eq!(embedded(&dir, html), ["RobotoExtremo-Regular"]);
}
