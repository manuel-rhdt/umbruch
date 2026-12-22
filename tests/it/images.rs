//! `<img>`: JPEG and PNG files are embedded without decoding, GIF and WebP files are decoded, SVG files are drawn as vector
//! graphics, and all are laid out as replaced boxes.

use crate::common;

use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/images")
}

struct Rendered {
    /// The PDF with uncompressed content streams, as text.
    pdf: String,
    /// The border boxes (x, y, width, height in points) of the `<img>` elements in tree order.
    images: Vec<[f64; 4]>,
    /// The (zero-based) page of each of them.
    pages: Vec<u64>,
    log: String,
}

fn boxes_of(node: &serde_json::Value, out: &mut Vec<[f64; 4]>, pages: &mut Vec<u64>) {
    if node["tag"] == "img" {
        let b = &node["border_box"];
        let get = |key: &str| b[key].as_f64().unwrap() * 0.75;
        out.push([get("x"), get("y"), get("width"), get("height")]);
        pages.push(node["page"].as_u64().unwrap_or(0));
    }
    for child in node["children"].as_array().into_iter().flatten() {
        boxes_of(child, out, pages);
    }
}

/// Renders `html`, whose `src` attributes are relative to `tests/images`.
fn render(name: &str, html: &str) -> Rendered {
    let dir = crate::common::tmp_dir(module_path!());
    let input = fixtures().join(format!("_{}.html", name));
    let output = dir.join(format!("images__{}.pdf", name));
    let layout = dir.join(format!("images__{}.json", name));
    std::fs::write(&input, html).unwrap();
    let out = common::umbruch()
        .unwrap()
        .env("RUST_LOG", "warn")
        .args(["--no-compression", "--no-system-fonts", "--dump-layout"])
        .arg(&layout)
        .arg(&input)
        .arg(&output)
        .output()
        .unwrap();
    std::fs::remove_file(&input).unwrap();
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{}", log);
    let dump: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(layout).unwrap()).unwrap();
    let mut images = vec![];
    let mut pages = vec![];
    boxes_of(&dump["document"], &mut images, &mut pages);
    Rendered {
        pdf: String::from_utf8_lossy(&std::fs::read(output).unwrap()).into_owned(),
        images,
        pages,
        log,
    }
}

const PAGE: &str = "<style>@page{size: 300pt 300pt;margin:20pt}</style>";

fn assert_close(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 0.1, "{} != {}", actual, expected);
}

fn count(pdf: &str, needle: &str) -> usize {
    pdf.matches(needle).count()
}

fn svg_form_draw(pdf: &str) -> &str {
    pdf.lines()
        .find(|line| line.contains(" cm /X") && line.contains(" Do "))
        .expect("missing SVG Form placement and draw operators")
}

#[test]
fn an_image_is_as_big_as_its_pixels() {
    // 40 x 20 pixels are 30 x 15 points
    let r = render("natural", &format!("{PAGE}<img src=\"red.jpg\">"));
    assert_eq!(r.images.len(), 1);
    assert_close(r.images[0][2], 30.0);
    assert_close(r.images[0][3], 15.0);
    assert_eq!(count(&r.pdf, "/DCTDecode"), 1);
}

#[test]
fn the_other_side_follows_the_proportions() {
    let r = render(
        "ratio",
        &format!(
            "{PAGE}<img src=\"red.jpg\" style=\"width:60px\">\
             <img src=\"red.jpg\" style=\"height:10px\">\
             <img src=\"red.jpg\" width=\"20\">\
             <img src=\"red.jpg\" height=\"10\">\
             <img src=\"red.jpg\" width=\"20\" height=\"20\">\
             <img src=\"red.jpg\" style=\"display:block\">"
        ),
    );
    let sizes: Vec<_> = r.images.iter().map(|b| (b[2], b[3])).collect();
    let expected = [
        (45.0, 22.5),
        (15.0, 7.5),
        (15.0, 7.5),
        (15.0, 7.5),
        (15.0, 15.0),
        (30.0, 15.0),
    ];
    assert_eq!(sizes.len(), expected.len(), "{:?}", sizes);
    for (actual, expected) in sizes.iter().zip(expected) {
        assert_close(actual.0, expected.0);
        assert_close(actual.1, expected.1);
    }
}

#[test]
fn css_inline_and_block_images() {
    let r = render(
        "display",
        &format!(
            "{PAGE}<p>a<img src=\"red.jpg\" style=\"display:inline\">b</p>\
             <img src=\"red.jpg\" style=\"display:block;max-width:10px\">"
        ),
    );
    assert_eq!(r.images.len(), 2);
    assert_close(r.images[0][2], 30.0);
    // `max-width` clips the width and the proportions follow
    assert_close(r.images[1][2], 7.5);
    assert_close(r.images[1][3], 3.75);
}

#[test]
fn images_in_the_cells_of_a_table_share_the_width_of_the_table() {
    // (an image that is wider than the table, with `max-width: 100%` or `width: 100%`, can be
    // shrunk to what its column gets: its percentage is cyclic and counts as zero for the
    // minimum width of the column)
    for style in ["width:400px;max-width:100%", "width:100%", "max-width:100%;width:auto"] {
        let cell = format!("<td style=\"padding:0\"><img src=\"red.jpg\" style=\"{style}\"></td>");
        let r = render(
            "table_share",
            &format!("{PAGE}<table style=\"width:240px;border-spacing:0\"><tr>{cell}{cell}{cell}</tr></table>"),
        );
        assert_eq!(r.images.len(), 3, "{style}");
        let widths: Vec<_> = r.images.iter().map(|b| b[2]).collect();
        for (index, image) in r.images.iter().enumerate() {
            // (the third of 240px)
            if style.contains("auto") {
                // an image that has no size of its own other than its pixels is not stretched
                assert_close(image[2], 30.0);
            } else {
                assert_close(image[2], 60.0);
                assert_close(image[0] - r.images[0][0], 60.0 * index as f64);
            }
        }
        assert_eq!(widths.len(), 3);
    }
}

#[test]
fn a_fixed_width_image_is_not_shrunk_by_its_table() {
    let cell = "<td style=\"padding:0\"><img src=\"red.jpg\" width=\"200\"></td>";
    let r = render("table_fixed", &format!("{PAGE}<table style=\"width:240px;border-spacing:0\"><tr>{cell}{cell}</tr></table>"));
    assert_eq!(r.images.len(), 2);
    assert_close(r.images[0][2], 150.0);
    assert_close(r.images[1][2], 150.0);
}

#[test]
fn author_css_can_override_image_dimension_hints() {
    let r = render(
        "override_dimensions",
        &format!(
            "{PAGE}<img src=\"red.jpg\" width=\"60\" height=\"60\" style=\"width:30px;height:auto\">\
             <img src=\"red.jpg\" width=\"80\" style=\"width:auto\">\
             <img src=\"red.jpg\" width=\"80\" height=\"80\" style=\"display:block;max-width:30px;height:auto\">"
        ),
    );
    let sizes: Vec<_> = r.images.iter().map(|b| (b[2], b[3])).collect();
    let expected = [(22.5, 11.25), (30.0, 15.0), (22.5, 11.25)];
    assert_eq!(sizes.len(), expected.len(), "{sizes:?}");
    for (actual, expected) in sizes.iter().zip(expected) {
        assert_close(actual.0, expected.0);
        assert_close(actual.1, expected.1);
    }
}

#[test]
fn an_image_sits_on_the_baseline() {
    let r = render("baseline", &format!("{PAGE}<p>text<img src=\"red.jpg\">text</p>"));
    // the bottom of the image is the baseline of the line, so the paragraph is taller than the
    // image but the image is not centered in it
    let [_, y, _, h] = r.images[0];
    assert!(y + h > 20.0 + 15.0, "bottom of the image at {}", y + h);
}

#[test]
fn every_image_file_is_embedded_once() {
    let r = render(
        "dedupe",
        &format!(
            "{PAGE}<img src=\"red.jpg\"><img src=\"red.jpg\"><img src=\"./red.jpg\">\
             <img src=\"gray.jpg\">"
        ),
    );
    // the file is written once, however often it is painted; `./red.jpg` is another name
    assert_eq!(count(&r.pdf, "/Subtype /Image"), 3, "{}", r.log);
    assert_eq!(count(&r.pdf, " Do "), 4);
}

#[test]
fn jpeg_color_spaces() {
    let r = render(
        "spaces",
        &format!(
            "{PAGE}<img src=\"red.jpg\"><img src=\"gray.jpg\"><img src=\"cmyk.jpg\">\
             <img src=\"progressive.jpg\">"
        ),
    );
    assert_eq!(r.images.len(), 4);
    assert_eq!(count(&r.pdf, "/DeviceRGB"), 2, "{}", r.log);
    assert_eq!(count(&r.pdf, "/DeviceGray"), 1);
    assert_eq!(count(&r.pdf, "/DeviceCMYK"), 1);
}

#[test]
fn the_file_is_embedded_unchanged() {
    let file = std::fs::read(fixtures().join("red.jpg")).unwrap();
    let r = render("unchanged", &format!("{PAGE}<img src=\"red.jpg\">"));
    let pdf = std::fs::read(
        crate::common::tmp_dir(module_path!()).join("images__unchanged.pdf"),
    )
    .unwrap();
    assert!(
        pdf.windows(file.len()).any(|window| window == file.as_slice()),
        "the JPEG file is not in the PDF\n{}",
        r.log
    );
}

#[test]
fn data_uris() {
    let file = std::fs::read(fixtures().join("red.jpg")).unwrap();
    let encoded = encode_base64(&file);
    let r = render(
        "data",
        &format!("{PAGE}<img src=\"data:image/jpeg;base64,{encoded}\">"),
    );
    assert_eq!(r.images.len(), 1);
    assert_close(r.images[0][2], 30.0);
    assert_eq!(count(&r.pdf, "/DCTDecode"), 1);
}

#[test]
fn an_image_that_cannot_be_used_is_an_empty_box() {
    for (name, src, message) in [
        ("missing", "nothing.jpg", "cannot read"),
        ("escape", "../../Cargo.toml", "outside of the directory"),
        ("remote", "https://example.com/a.jpg", "not supported"),
        ("not_a_jpeg", "not_a_jpeg.jpg", "JPEG, PNG, GIF, WebP and SVG"),
    ] {
        let r = render(name, &format!("{PAGE}<p>a<img src=\"{src}\">b</p>"));
        assert!(r.log.contains(message), "{}: {}", name, r.log);
        assert_eq!(count(&r.pdf, "/Subtype /Image"), 0, "{}", name);
        assert_close(r.images[0][2], 0.0);
        assert_close(r.images[0][3], 0.0);
    }
}

#[test]
fn png_files_are_embedded_without_decoding() {
    let r = render(
        "png",
        &format!("{PAGE}<img src=\"red.png\"><img src=\"gray.png\"><img src=\"palette.png\">"),
    );
    assert_eq!(r.images.len(), 3, "{}", r.log);
    for image in &r.images {
        // 40 x 20 pixels
        assert_close(image[2], 30.0);
        assert_close(image[3], 15.0);
    }
    assert_eq!(count(&r.pdf, "/Subtype /Image"), 3, "{}", r.log);
    assert_eq!(count(&r.pdf, "/Predictor 15"), 3);
    assert_eq!(count(&r.pdf, "/DCTDecode"), 0);
    assert_eq!(count(&r.pdf, "/Indexed /DeviceRGB 2"), 1);
    // the transparent palette entry
    assert_eq!(count(&r.pdf, "/Mask [ 0 0 ]"), 1);
}

#[test]
fn the_file_type_is_not_taken_from_the_name() {
    // a PNG called `.jpg` and a JPEG called `.png`
    let dir = fixtures();
    std::fs::copy(dir.join("red.png"), dir.join("_png_as.jpg")).unwrap();
    std::fs::copy(dir.join("red.jpg"), dir.join("_jpg_as.png")).unwrap();
    let r = render("sniff", &format!("{PAGE}<img src=\"_png_as.jpg\"><img src=\"_jpg_as.png\">"));
    std::fs::remove_file(dir.join("_png_as.jpg")).unwrap();
    std::fs::remove_file(dir.join("_jpg_as.png")).unwrap();
    assert_eq!(count(&r.pdf, "/Predictor 15"), 1, "{}", r.log);
    assert_eq!(count(&r.pdf, "/DCTDecode"), 1);
}

#[test]
fn png_files_with_alpha_become_soft_masks() {
    let r = render(
        "png_alpha",
        &format!(
            "{PAGE}<img src=\"alpha.png\"><img src=\"gray_alpha.png\"><img src=\"alpha16.png\">\
             <img src=\"palette_alpha.png\">"
        ),
    );
    assert_eq!(r.images.len(), 4, "{}", r.log);
    for image in &r.images {
        assert_close(image[2], 30.0);
        assert_close(image[3], 15.0);
    }
    // the pixels are decoded: no PNG predictor, an image and a soft mask for each
    assert_eq!(count(&r.pdf, "/Predictor"), 0, "{}", r.log);
    assert_eq!(count(&r.pdf, "/SMask"), 4, "{}", r.log);
    assert_eq!(count(&r.pdf, "/Subtype /Image"), 8);
}

#[test]
fn gif_and_webp_files_are_decoded() {
    let r = render(
        "gif_webp",
        &format!(
            "{PAGE}<img src=\"gradient.gif\"><img src=\"transparent.gif\"><img src=\"animated.gif\">\
             <img src=\"gradient.webp\"><img src=\"alpha.webp\"><img src=\"animated.webp\">"
        ),
    );
    assert_eq!(r.images.len(), 6, "{}", r.log);
    for image in &r.images {
        assert_close(image[2], 30.0);
        assert_close(image[3], 15.0);
    }
    // raw pixels, no JPEG or PNG stream; the two files with transparency have a soft mask
    assert_eq!(count(&r.pdf, "/DCTDecode"), 0, "{}", r.log);
    assert_eq!(count(&r.pdf, "/Predictor"), 0, "{}", r.log);
    assert_eq!(count(&r.pdf, "/SMask"), 2, "{}", r.log);
    assert_eq!(count(&r.pdf, "/Subtype /Image"), 8, "{}", r.log);
}

#[test]
fn gif_and_webp_files_are_recognized_by_their_contents_in_svg_images() {
    let gif = encode_base64(&std::fs::read(fixtures().join("gradient.gif")).unwrap());
    let webp = encode_base64(&std::fs::read(fixtures().join("alpha.webp")).unwrap());
    let r = render(
        "svg_gif_webp",
        &format!(
            "{PAGE}<svg width=\"60\" height=\"20\">\
             <image href=\"data:image/gif;base64,{gif}\" width=\"30\" height=\"15\"/>\
             <image href=\"data:image/webp;base64,{webp}\" x=\"30\" width=\"30\" height=\"15\"/></svg>"
        ),
    );
    assert!(!r.log.contains("not supported"), "{}", r.log);
    assert_eq!(count(&r.pdf, "/Subtype /Image"), 3, "{}", r.log);
}

#[test]
fn interlaced_png_files_are_decoded() {
    let r = render("png_interlaced", &format!("{PAGE}<img src=\"interlaced.png\">"));
    assert_eq!(r.images.len(), 1, "{}", r.log);
    assert_close(r.images[0][2], 30.0);
    assert_eq!(count(&r.pdf, "/Subtype /Image"), 1, "{}", r.log);
    assert_eq!(count(&r.pdf, "/Predictor"), 0);
    assert_eq!(count(&r.pdf, "/SMask"), 0);
}

#[test]
fn a_png_that_is_damaged_is_an_empty_box() {
    // the data of the file stops in the middle
    let mut file = std::fs::read(fixtures().join("alpha.png")).unwrap();
    file.truncate(file.len() - 30);
    let encoded = encode_base64(&file);
    let r = render(
        "png_damaged",
        &format!("{PAGE}<p>a<img src=\"data:image/png;base64,{encoded}\">b</p>"),
    );
    assert!(r.log.contains("PNG"), "{}", r.log);
    assert_eq!(count(&r.pdf, "/Subtype /Image"), 0);
    assert_close(r.images[0][2], 0.0);
}

#[test]
fn an_image_with_too_many_pixels_is_an_empty_box_and_does_not_end_the_process() {
    // the header of a PNG file that claims 65535 x 65535 pixels (17 GB as RGBA), and nothing more
    let mut file = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    file.extend(65535u32.to_be_bytes());
    file.extend(65535u32.to_be_bytes());
    file.extend([8, 6, 0, 0, 0]);
    let encoded = encode_base64(&file);
    let r = render(
        "png_too_large",
        &format!("{PAGE}<p>a<img src=\"data:image/png;base64,{encoded}\">b</p>"),
    );
    assert!(r.log.contains("too large"), "{}", r.log);
    assert_eq!(count(&r.pdf, "/Subtype /Image"), 0);
    assert_close(r.images[0][2], 0.0);
}

#[test]
fn an_image_that_does_not_fit_moves_to_the_next_page() {
    let r = render(
        "pages",
        &format!(
            "{PAGE}<img src=\"red.jpg\" style=\"display:block;width:200px;height:150pt\">\
             <img src=\"red.jpg\" style=\"display:block;width:200px;height:150pt\">"
        ),
    );
    assert_eq!(r.pages, [0, 1]);
    assert_eq!(count(&r.pdf, "/Subtype /Image"), 1);
    assert_eq!(count(&r.pdf, " Do "), 2);
}

/// An SVG document that is 40 x 20 pixels, with the shapes of `body`.
fn svg(body: &str) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"20\" viewBox=\"0 0 40 20\">{body}</svg>"
    )
}

/// A `data:` URI of an SVG document, percent-encoded.
fn svg_uri(document: &str) -> String {
    let mut out = String::from("data:image/svg+xml,");
    for byte in document.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~/ =:".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{:02X}", byte));
        }
    }
    out
}

#[test]
fn an_svg_is_a_form_of_its_size() {
    let r = render(
        "svg_size",
        &format!("{PAGE}<img src=\"vector.svg\" style=\"display:block\">"),
    );
    assert_eq!(r.images.len(), 1, "{}", r.log);
    // 40 x 20 pixels
    assert_close(r.images[0][2], 30.0);
    assert_close(r.images[0][3], 15.0);
    assert_eq!(count(&r.pdf, "/Subtype /Form"), 1, "{}", r.log);
    assert_eq!(count(&r.pdf, "/Subtype /Image"), 0);
    // the gradient is vector graphics too
    assert_eq!(count(&r.pdf, "/ShadingType 2"), 1);
    // The shared form is already in PDF points, so its natural placement only translates it.
    assert_eq!(
        r.pdf.lines().find(|line| line.starts_with("/BBox ")),
        Some("/BBox [ 0 0 30 15 ]")
    );
    let draw = svg_form_draw(&r.pdf);
    assert!(
        draw.contains("1 0 0 1 20.02 264.98 cm /X"),
        "unexpected SVG placement: {draw}"
    );
}

#[test]
fn an_svg_follows_the_proportions_like_other_images() {
    let r = render(
        "svg_ratio",
        &format!(
            "{PAGE}<img src=\"vector.svg\" style=\"width:60px\">\
             <img src=\"vector.svg\" style=\"height:10px\">"
        ),
    );
    assert_close(r.images[0][2], 45.0);
    assert_close(r.images[0][3], 22.5);
    assert_close(r.images[1][2], 15.0);
    assert_close(r.images[1][3], 7.5);
    // the form is written once
    assert_eq!(count(&r.pdf, "/Subtype /Form"), 1);
}

#[test]
fn an_svg_is_centered_in_a_box_of_another_shape() {
    // 40 x 20 pixels in a box of 20 x 20 pixels: half the scale, and centered vertically
    let r = render(
        "svg_fit",
        &format!("{PAGE}<img src=\"vector.svg\" style=\"display:block;width:20px;height:20px\">"),
    );
    assert_close(r.images[0][2], 15.0);
    assert_close(r.images[0][3], 15.0);
    // The 7.5pt-tall form is inset by 3.75pt from the bottom of the 15pt-tall clip.
    let draw = svg_form_draw(&r.pdf);
    assert!(
        draw.contains("20.02 264.98 15 15 re W n 0.5 0 0 0.5 20.02 268.73 cm /X"),
        "unexpected centered SVG placement: {draw}"
    );
}

#[test]
fn svg_data_uris() {
    let document = svg("<rect width=\"40\" height=\"20\" fill=\"#c00\"/>");
    let encoded = encode_base64(document.as_bytes());
    for uri in [svg_uri(&document), format!("data:image/svg+xml;base64,{encoded}")] {
        let r = render("svg_data", &format!("{PAGE}<img src=\"{uri}\">"));
        assert_eq!(r.images.len(), 1, "{}", r.log);
        assert_close(r.images[0][2], 30.0);
        assert_eq!(count(&r.pdf, "/Subtype /Form"), 1, "{}", r.log);
        assert!(r.pdf.contains("0.8 0 0 rg"), "{}", r.pdf);
    }
}

#[test]
fn an_svg_that_is_not_valid_is_an_empty_box() {
    let r = render("svg_invalid", &format!("{PAGE}<p>a<img src=\"{}\">b</p>", svg_uri("<svg><rect")));
    assert!(r.log.contains("invalid SVG"), "{}", r.log);
    assert_eq!(count(&r.pdf, "/Subtype /Form"), 0);
    assert_close(r.images[0][2], 0.0);
}

#[test]
fn what_an_svg_draws() {
    let body = "\
        <defs>\
          <linearGradient id=\"r\" gradientUnits=\"userSpaceOnUse\" x2=\"10\" spreadMethod=\"repeat\">\
            <stop offset=\"0\" stop-color=\"#000\"/><stop offset=\"1\" stop-color=\"#fff\"/></linearGradient>\
          <radialGradient id=\"q\"><stop offset=\"0\" stop-color=\"#fff\"/><stop offset=\"1\" stop-color=\"#000\"/></radialGradient>\
          <clipPath id=\"c\"><circle cx=\"10\" cy=\"10\" r=\"8\"/></clipPath>\
          <mask id=\"m\"><rect width=\"40\" height=\"20\" fill=\"#888\"/></mask>\
          <pattern id=\"p\" width=\"4\" height=\"4\" patternUnits=\"userSpaceOnUse\"><rect width=\"2\" height=\"2\"/></pattern>\
        </defs>\
        <rect width=\"20\" height=\"10\" fill=\"url(#r)\"/>\
        <rect y=\"10\" width=\"20\" height=\"10\" fill=\"url(#q)\"/>\
        <rect x=\"20\" width=\"20\" height=\"10\" fill=\"url(#p)\" clip-path=\"url(#c)\"/>\
        <g opacity=\"0.5\" mask=\"url(#m)\"><rect x=\"20\" y=\"10\" width=\"20\" height=\"10\" stroke=\"#00f\" stroke-dasharray=\"2 1\" fill=\"#ff0\"/></g>\
        <text x=\"1\" y=\"19\" font-size=\"6\" font-family=\"sans-serif\">Aa</text>";
    let r = render("svg_features", &format!("{PAGE}<img src=\"{}\">", svg_uri(&svg(body))));
    assert_eq!(r.images.len(), 1, "{}", r.log);
    // two gradients, repeated and radial
    assert_eq!(count(&r.pdf, "/ShadingType 2"), 1, "{}", r.log);
    assert_eq!(count(&r.pdf, "/ShadingType 3"), 1);
    assert_eq!(count(&r.pdf, "/PatternType 1"), 1);
    // the clip path
    assert!(r.pdf.contains("W n"), "{}", r.pdf);
    // the opacity of the group applies to the group as a whole, through a transparency group (the
    // path has a fill and a stroke, which overlap)
    assert!(r.pdf.contains("/S /Transparency"));
    assert!(r.pdf.contains("/ca 0.5"));
    assert!(r.pdf.contains("/Luminosity"));
    assert!(r.pdf.contains("[ 1.5 0.75 ] 0 d"), "{}", r.pdf);
    // Solid SVG text stays selectable through the shared glyph commands.
    assert!(r.pdf.contains("/Font << /F0"), "{}", r.log);
}

#[test]
fn an_svg_cannot_read_what_a_document_cannot() {
    let r = render("svg_sandbox", &format!("{PAGE}<img src=\"nested.svg\">"));
    // the image inside of the directory is embedded (once, although it is used twice)
    assert_eq!(count(&r.pdf, "/DCTDecode"), 1, "{}", r.log);
    assert_eq!(count(&r.pdf, "/Subtype /Image"), 1);
    assert!(r.log.contains("outside of the directory"), "{}", r.log);
    assert!(r.log.contains("not supported"), "{}", r.log);
}

#[test]
fn filters_are_ignored_with_a_warning() {
    let body = "<filter id=\"f\"><feGaussianBlur stdDeviation=\"2\"/></filter>\
                <rect width=\"20\" height=\"10\" filter=\"url(#f)\"/>";
    let r = render("svg_filter", &format!("{PAGE}<img src=\"{}\">", svg_uri(&svg(body))));
    assert!(r.log.contains("filters are not supported"), "{}", r.log);
    assert_eq!(count(&r.pdf, "/Subtype /Form"), 1);
}

fn encode_base64(data: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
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

/// The box of the first element with the tag in a layout dump.
fn find_box(node: &serde_json::Value, tag: &str) -> Option<[f64; 4]> {
    if node["tag"] == tag {
        return Some(["x", "y", "width", "height"].map(|key| node["border_box"][key].as_f64().unwrap()));
    }
    node["children"].as_array()?.iter().find_map(|child| find_box(child, tag))
}

/// Renders `body` and returns the PDF, the layout dump and the log.
fn embedded(name: &str, body: &str) -> (String, serde_json::Value, String) {
    let rendered = render(&format!("embedded_{name}"), &format!("{PAGE}<style>body {{ margin: 0 }}</style>{body}"));
    let layout = crate::common::tmp_dir(module_path!()).join(format!("images__embedded_{name}.json"));
    let dump: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(layout).unwrap()).unwrap();
    (rendered.pdf, dump["document"].clone(), rendered.log)
}

#[test]
fn objects_embeds_and_posters_show_an_image() {
    let (_, dump, _) = embedded("reference", "<img src=red.png>");
    let natural = find_box(&dump, "img").unwrap();
    for (tag, html) in [
        ("object", "<object data=red.png>fallback</object>"),
        ("embed", "<embed src=red.png type=image/png>"),
        ("video", "<video poster=red.png><p>fallback</p></video>"),
    ] {
        let (pdf, dump, log) = embedded(tag, html);
        assert_eq!(find_box(&dump, tag).unwrap(), natural, "{tag}");
        assert_eq!(count(&pdf, "/Subtype /Image"), 1, "{tag}");
        // (the fallback content makes no text)
        assert_eq!(count(&pdf, "/Type /Font"), 0, "{tag}");
        assert!(!log.contains("cannot load") && !log.contains("not shown"), "{log}");

        // the attributes set the size, and CSS overrides them
        let sized = html.replacen(&format!("<{tag}"), &format!("<{tag} width=40 height=20 style='height: 30px'"), 1);
        let (_, dump, _) = embedded(&format!("{tag}_sized"), &sized);
        assert_eq!(find_box(&dump, tag).unwrap()[2..], [40.0, 30.0], "{tag}");
    }
}

#[test]
fn an_object_without_an_image_shows_its_fallback_content() {
    for (name, attributes, warns) in [
        ("missing", "data=missing.png", true),
        ("html", "data=page.html type=text/html", true),
        ("nothing", "", false),
    ] {
        let (pdf, dump, log) = embedded(name, &format!("<object {attributes}><img src=red.png></object>"));
        assert!(find_box(&dump, "img").is_some(), "{name}");
        assert_eq!(count(&pdf, "/Subtype /Image"), 1, "{name}");
        assert_eq!(log.contains("of an <object> is not shown"), warns, "{name}: {log}");
    }
    // of nested objects, the first one that can be shown is
    let (pdf, _, _) = embedded("nested", "<object data=missing.png><object data=red.png>text</object></object>");
    assert_eq!((count(&pdf, "/Subtype /Image"), count(&pdf, "/Type /Font")), (1, 0));
}

#[test]
fn a_poster_keeps_its_proportions() {
    // (`object-fit: contain` is the default of a `<video>`: the drawing is smaller than the box)
    let (video, _, _) = embedded("poster_fit", "<video poster=red.png style='width: 200px; height: 20px'></video>");
    let (contain, _, _) = embedded("img_contain", "<img src=red.png style='object-fit: contain; width: 200px; height: 20px'>");
    let (fill, _, _) = embedded("img_fill", "<img src=red.png style='width: 200px; height: 20px'>");
    let drawn = |pdf: &str| pdf.lines().filter(|line| line.contains(" cm")).map(str::to_owned).collect::<Vec<_>>();
    assert!(!drawn(&video).is_empty());
    assert_eq!(drawn(&video), drawn(&contain));
    assert_ne!(drawn(&video), drawn(&fill));
}
