//! `url()` images as the layers of a background, checked by looking for the images in the PDF.

use crate::common;

/// A 4 x 4 pixel PNG.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAIAAAAmkwkpAAAAEElEQVR4nGP4z8AARwzEcQCukw/x0F8jngAAAABJRU5ErkJggg==";

/// The text of the PDF of `html` (written to `dir/name.html`), with the content streams not
/// compressed, and the number of times that an image is painted in it.
fn render(dir: &std::path::Path, name: &str, html: &str) -> (String, usize) {
    std::fs::create_dir_all(dir).unwrap();
    let input = dir.join(format!("{name}.html"));
    std::fs::write(&input, html).unwrap();
    let output = dir.join(format!("{name}.pdf"));
    let result = common::umbruch()
        .unwrap()
        .arg("--no-compression")
        .arg(&input)
        .arg(&output)
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let pdf = String::from_utf8_lossy(&std::fs::read(output).unwrap()).into_owned();
    let painted = common::do_operators(&pdf).len();
    (pdf, painted)
}

fn dir(name: &str) -> std::path::PathBuf {
    crate::common::tmp_dir(module_path!()).join(format!("background_images__{name}"))
}

fn page(style: &str) -> String {
    format!(
        r#"<!DOCTYPE html><style>@page {{ margin: 0 }} body {{ margin: 0 }}</style><div style="width: 100px; height: 60px; {style}"></div>"#
    )
}

#[test]
fn a_data_uri_is_painted_once_without_repeat() {
    let (pdf, painted) = render(&dir("data"), "once", &page(&format!("background: url(data:image/png;base64,{PNG}) no-repeat")));
    assert!(pdf.contains("/Subtype /Image"), "the image is embedded");
    assert_eq!(painted, 1);
}

#[test]
fn a_repeated_image_is_painted_in_every_tile() {
    // 100 x 60 box, 25 x 20 tiles: 4 x 3
    let (pdf, painted) = render(
        &dir("repeat"),
        "tiles",
        &page(&format!("background-image: url(data:image/png;base64,{PNG}); background-size: 25px 20px")),
    );
    assert_eq!(pdf.matches("/Subtype /Image").count(), 1, "the image is embedded once");
    assert_eq!(painted, 12);
}

#[test]
fn a_relative_url_in_a_style_sheet_is_relative_to_the_style_sheet() {
    let dir = dir("sheet");
    std::fs::create_dir_all(dir.join("css")).unwrap();
    std::fs::create_dir_all(dir.join("img")).unwrap();
    let png = {
        // decode the base64 by hand: no extra dependency for a test
        let table = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut bytes = vec![];
        let (mut buffer, mut bits) = (0u32, 0);
        for c in PNG.bytes().filter(|&c| c != b'=') {
            buffer = (buffer << 6) | table.iter().position(|&t| t == c).unwrap() as u32;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                bytes.push((buffer >> bits) as u8);
                buffer &= (1 << bits) - 1;
            }
        }
        bytes
    };
    std::fs::write(dir.join("img/dot.png"), png).unwrap();
    std::fs::write(dir.join("css/style.css"), "div { background: url(../img/dot.png) no-repeat }").unwrap();
    let html = r#"<!DOCTYPE html><link rel="stylesheet" href="css/style.css"><style>@page { margin: 0 } body { margin: 0 }</style><div style="width: 100px; height: 60px"></div>"#;
    let (pdf, painted) = render(&dir, "doc", html);
    assert!(pdf.contains("/Subtype /Image"));
    assert_eq!(painted, 1);
}

#[test]
fn a_file_outside_of_the_document_directory_is_not_read() {
    let (pdf, painted) = render(&dir("outside"), "outside", &page("background: url(../../../../../../etc/hostname) no-repeat"));
    assert!(!pdf.contains("/Subtype /Image"));
    assert_eq!(painted, 0);
}

#[test]
fn cover_scales_the_image_to_fill_the_box() {
    // the box is 100 x 60, so a 4 x 4 image is drawn 100 x 100: one tile, clipped to the box
    let (_, painted) = render(
        &dir("cover"),
        "cover",
        &page(&format!("background: url(data:image/png;base64,{PNG}) center / cover no-repeat")),
    );
    assert_eq!(painted, 1);
}

#[test]
fn the_background_of_the_page_and_of_the_canvas_are_painted() {
    let at_page = format!(
        r#"<!DOCTYPE html><style>@page {{ margin: 20px; background: url(data:image/png;base64,{PNG}) no-repeat }} body {{ margin: 0 }}</style><p>text</p>"#
    );
    let (_, painted) = render(&dir("page"), "page", &at_page);
    assert_eq!(painted, 1);
    // the background of the root element covers the whole canvas
    let canvas = format!(
        r#"<!DOCTYPE html><style>html {{ background: url(data:image/png;base64,{PNG}) no-repeat }} body {{ margin: 0 }}</style><p>text</p>"#
    );
    let (_, painted) = render(&dir("canvas"), "canvas", &canvas);
    assert_eq!(painted, 1);
}

/// `background-origin` moves the positioning area: with padding and border, the image is at
/// another place for each of the boxes, and the shorthand takes the box as the origin.
#[test]
fn the_origin_box_positions_the_image() {
    let image = format!("url(data:image/png;base64,{PNG}) no-repeat");
    let boxed = |origin: &str| {
        let (pdf, painted) = render(
            &dir("origin"),
            &format!("origin_{origin}"),
            &page(&format!("padding: 10px; border: 5px solid; background: {image}; background-origin: {origin}")),
        );
        assert_eq!(painted, 1);
        pdf
    };
    let (padding, border, content) = (boxed("padding-box"), boxed("border-box"), boxed("content-box"));
    assert_ne!(padding, border);
    assert_ne!(padding, content);
    assert_ne!(border, content);
    // padding-box is the initial value
    let (initial, _) = render(&dir("origin"), "origin_initial", &page(&format!("padding: 10px; border: 5px solid; background: {image}")));
    assert_eq!(initial, padding);
    // the shorthand: `border-box` is the origin and the clip
    let (shorthand, _) = render(
        &dir("origin"),
        "origin_shorthand",
        &page(&format!("padding: 10px; border: 5px solid; background: {image} border-box")),
    );
    assert_eq!(shorthand, border);
    // one box is the clip too: this one differs from the origin alone
    let (clipped, _) = render(
        &dir("origin"),
        "origin_clipped",
        &page(&format!("padding: 10px; border: 5px solid; background: {image} content-box")),
    );
    assert_ne!(clipped, content, "the clip is the content box too");
    let (longhand, _) = render(
        &dir("origin"),
        "origin_longhand",
        &page(&format!("padding: 10px; border: 5px solid; background: {image}; background-origin: border-box")),
    );
    assert_eq!(shorthand, longhand);
}

/// Where the image is painted on every page, as `[x, y, width, height]` in px from the top left
/// corner of the page: the matrices in front of the `Do` operators, on pages of 400px by 300px.
fn placements(name: &str, html: &str) -> Vec<Vec<f32>> {
    let style = "@page { size: 400px 300px; margin: 40px } body { margin: 0 }";
    let (pdf, _) = render(&dir("attachment"), name, &format!("<!DOCTYPE html><style>{style}</style>{html}"));
    let words: Vec<&str> = pdf.split_whitespace().collect();
    let mut found = vec![];
    for (index, _) in words.iter().enumerate().filter(|&(_, word)| *word == "Do") {
        // `a b c d e f cm /Name Do`
        assert_eq!(words[index - 2], "cm", "{:?}", &words[index - 9..index]);
        let m: Vec<f32> = words[index - 8..index - 2].iter().map(|word| word.parse().unwrap()).collect();
        let px = |pt: f32| (pt / 0.75).round();
        found.push(vec![px(m[4]), px(225.0 - m[5] - m[3]), px(m[0]), px(m[3])]);
    }
    found
}

/// A box whose content starts at 20px, 10px of the content area of the page.
fn attached(style: &str, content: &str) -> String {
    format!(
        r#"<div style="margin: 10px 0 0 20px; width: 100px; height: 60px; padding: 5px; {style}">{content}</div>"#
    )
}

fn image(rest: &str) -> String {
    format!("background: url(data:image/png;base64,{PNG}) no-repeat {rest}")
}

#[test]
fn a_fixed_background_is_positioned_in_the_content_area_of_every_page() {
    // the page area starts at 40px, 40px, and the box at 60px, 50px
    let scroll = placements("scroll", &attached(&image("5px 7px / 30px 30px scroll"), ""));
    assert_eq!(scroll, [[65.0, 57.0, 30.0, 30.0]]);
    let fixed = image("50px 20px / 30px 30px fixed");
    assert_eq!(placements("fixed", &attached(&fixed, "")), [[90.0, 60.0, 30.0, 30.0]]);
    // `background-origin` has no effect
    let origin = format!("{fixed}; background-origin: content-box");
    assert_eq!(placements("fixed_origin", &attached(&origin, "")), [[90.0, 60.0, 30.0, 30.0]]);
    // percentages are of the page area, which is 320px by 220px
    let half = image("50% 50% / 25% 50% fixed");
    let html = format!(r#"<div style="height: 220px; {half}"></div>"#);
    assert_eq!(placements("fixed_percentage", &html), [[160.0, 95.0, 80.0, 110.0]]);

    // at the same place on every page, wherever the box is
    let two = format!(
        r#"<div style="{fixed}; height: 100px"></div><div style="{fixed}; break-before: page; margin-top: 15px; height: 100px"></div>"#
    );
    assert_eq!(placements("fixed_pages", &two), [[90.0, 60.0, 30.0, 30.0]; 2]);
    // and not painted outside of the box
    assert!(placements("fixed_outside", &attached(&image("0 150px / 30px 30px fixed"), "")).is_empty());
}

#[test]
fn a_fixed_background_inside_of_a_transform_is_a_scrolling_one() {
    let html = |attachment: &str| {
        let inner = attached(&image(&format!("5px 7px / 30px 30px {attachment}")), "");
        format!(r#"<div style="transform: translate(10px, 0)">{inner}</div>"#)
    };
    let scroll = placements("transform_scroll", &html("scroll"));
    assert_eq!(scroll.len(), 1);
    assert_eq!(placements("transform_fixed", &html("fixed")), scroll);
}

#[test]
fn a_fixed_background_of_the_canvas_and_of_the_page_differ() {
    let canvas = format!("<style>html {{ {} }}</style><p>one</p>", image("0 0 / 30px 30px fixed"));
    assert_eq!(placements("canvas_fixed", &canvas), [[40.0, 40.0, 30.0, 30.0]]);
    // the page is positioned with its margins
    let page = format!("<style>@page {{ {} }}</style><p>one</p>", image("100% 0 / 30px 30px fixed"));
    assert_eq!(placements("page_fixed", &page), [[370.0, 0.0, 30.0, 30.0]]);
}

#[test]
fn a_local_background_is_positioned_in_the_scrollable_overflow_area() {
    let local = image("100% 100% / 150px 90px local");
    // the content makes the area 5 + 160 + 5 px by 5 + 100 + 5 px large
    let content = r#"<p style="margin: 0; width: 160px; height: 100px"></p>"#;
    for overflow in ["hidden", "auto", "scroll"] {
        let html = attached(&format!("overflow: {overflow}; {local}"), content);
        assert_eq!(placements(&format!("local_{overflow}"), &html), [[80.0, 70.0, 150.0, 90.0]], "{overflow}");
    }
    // a box that is no scroll container has its own padding box, 110px by 70px
    for overflow in ["visible", "clip"] {
        let html = attached(&format!("overflow: {overflow}; {local}"), content);
        assert_eq!(placements(&format!("local_{overflow}"), &html), [[20.0, 30.0, 150.0, 90.0]], "{overflow}");
    }
    // what is not cut off by a box inside counts, and what is cut off does not
    let nested = |overflow: &str| {
        let inner = format!(r#"<div style="width: 50px; height: 20px; overflow: {overflow}">{content}</div>"#);
        placements(&format!("local_nested_{overflow}"), &attached(&format!("overflow: hidden; {local}"), &inner))
    };
    assert_eq!(nested("hidden"), [[20.0, 30.0, 150.0, 90.0]]);
    // (not in the flow of the outer box: without its padding at the end)
    assert_eq!(nested("visible"), [[75.0, 65.0, 150.0, 90.0]]);
    // what is in the columns of a box inside is in the box too: the second column starts at 50px
    let item = r#"<div style="width: 110px; height: 20px"></div>"#;
    let columns = format!(r#"<div style="columns: 2; column-gap: 0; width: 100px; height: 20px">{item}{item}</div>"#);
    let html = attached(&format!("overflow: hidden; {local}"), &columns);
    assert_eq!(placements("local_columns", &html), [[75.0, 30.0, 150.0, 90.0]]);
}
